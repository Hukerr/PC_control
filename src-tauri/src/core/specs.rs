use std::time::Instant;

use chrono::Local;
use serde_json::Value;

use crate::core::error::{AppError, AppResult};
use crate::core::types::{
    DiskSpecItem, GpuSpecItem, HardwareSpecSheet, HealthCheckItem, HealthCheckReport,
    MonitorSpecItem, NicSpecItem, RamModuleSpec,
};
use crate::core::{hardware, software, startup, sys_repair, system_info, win_util};

fn fmt_bytes_human(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.0} MB", bytes as f64 / MIB)
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn memory_type_label(smbios: u32) -> &'static str {
    match smbios {
        20 => "DDR",
        21 => "DDR2",
        24 => "DDR3",
        26 => "DDR4",
        27 | 28 | 29 => "LPDDR3",
        30 => "LPDDR4",
        34 => "DDR5",
        35 => "LPDDR5",
        _ => "RAM",
    }
}

pub fn format_spec_texts(sheet: &HardwareSpecSheet) -> (String, String) {
    let mut plain = Vec::new();
    plain.push(format!("=== 电脑硬件配置单 ({}) ===", sheet.computer_name));
    plain.push(format!("生成时间: {}", sheet.generated_at));
    plain.push(format!(
        "操作系统: {} {} (Build {}, {})",
        sheet.os_name, sheet.os_version, sheet.os_build, sheet.os_arch
    ));
    if !sheet.install_date.is_empty() {
        plain.push(format!("安装日期: {}", sheet.install_date));
    }
    plain.push(format!(
        "处理器  : {} ({} 核 {} 线程, 基准/标称 {} MHz)",
        sheet.cpu_name, sheet.cpu_cores, sheet.cpu_threads, sheet.cpu_max_mhz
    ));
    plain.push(format!(
        "主板    : {} {} | BIOS: {} ({})",
        sheet.board_vendor, sheet.board_product, sheet.bios_version, sheet.bios_date
    ));
    plain.push(format!(
        "内存总计: {} ({} 根)",
        fmt_bytes_human(sheet.total_ram_bytes),
        sheet.ram_modules.len()
    ));
    for m in &sheet.ram_modules {
        plain.push(format!(
            "  - [{}] {} {} {} {} MHz {}",
            m.slot,
            fmt_bytes_human(m.capacity_bytes),
            m.memory_type,
            m.manufacturer,
            m.speed_mhz,
            m.part_number
        ));
    }
    for (i, g) in sheet.gpus.iter().enumerate() {
        let tag = if g.is_virtual { " [虚拟屏]" } else { "" };
        plain.push(format!(
            "显卡 #{}: {}{} ({}, 驱动 {})",
            i + 1,
            g.name,
            tag,
            g.vram_text,
            g.driver_version
        ));
    }
    for (i, mon) in sheet.monitors.iter().enumerate() {
        plain.push(format!(
            "显示器 #{}: {} {} {}",
            i + 1,
            mon.manufacturer,
            mon.model,
            mon.resolution
        ));
    }
    for (i, d) in sheet.disks.iter().enumerate() {
        plain.push(format!(
            "硬盘 #{}: {} ({}, {}, {})",
            i + 1,
            d.model,
            fmt_bytes_human(d.size_bytes),
            d.media_type,
            d.interface_type
        ));
    }
    for n in &sheet.nics {
        plain.push(format!(
            "网卡    : {} - {} ({}, {}, MAC {})",
            n.name, n.description, n.speed_label, n.status, n.mac_address
        ));
    }

    let mut md = Vec::new();
    md.push(format!("# 硬件配置单 · {}", sheet.computer_name));
    md.push(String::new());
    md.push(format!("> 生成时间：{}", sheet.generated_at));
    md.push(String::new());
    md.push("| 项目 | 配置详情 |".into());
    md.push("| --- | --- |".into());
    md.push(format!(
        "| 操作系统 | {} {} (Build {}, {}) |",
        sheet.os_name, sheet.os_version, sheet.os_build, sheet.os_arch
    ));
    md.push(format!(
        "| 处理器 | {} ({} 核 / {} 线程) |",
        sheet.cpu_name, sheet.cpu_cores, sheet.cpu_threads
    ));
    md.push(format!(
        "| 主板 | {} {} |",
        sheet.board_vendor, sheet.board_product
    ));
    md.push(format!(
        "| BIOS | {} {} ({}) |",
        sheet.bios_vendor, sheet.bios_version, sheet.bios_date
    ));
    let ram_desc = if sheet.ram_modules.is_empty() {
        fmt_bytes_human(sheet.total_ram_bytes)
    } else {
        let items: Vec<String> = sheet
            .ram_modules
            .iter()
            .map(|m| {
                format!(
                    "{} {} {} {}MHz",
                    fmt_bytes_human(m.capacity_bytes),
                    m.memory_type,
                    m.manufacturer,
                    m.speed_mhz
                )
            })
            .collect();
        format!("{} ({})", fmt_bytes_human(sheet.total_ram_bytes), items.join(" + "))
    };
    md.push(format!("| 内存 | {ram_desc} |"));
    for (i, g) in sheet.gpus.iter().enumerate() {
        let tag = if g.is_virtual { " (虚拟)" } else { "" };
        md.push(format!(
            "| 显卡 {} | {}{} · {} · 驱动 `{}` |",
            i + 1,
            g.name,
            tag,
            g.vram_text,
            g.driver_version
        ));
    }
    for (i, mon) in sheet.monitors.iter().enumerate() {
        md.push(format!(
            "| 显示器 {} | {} {} {} |",
            i + 1,
            mon.manufacturer,
            mon.model,
            mon.resolution
        ));
    }
    for (i, d) in sheet.disks.iter().enumerate() {
        md.push(format!(
            "| 硬盘 {} | {} ({}, {}) |",
            i + 1,
            d.model,
            fmt_bytes_human(d.size_bytes),
            d.media_type
        ));
    }
    for n in &sheet.nics {
        md.push(format!(
            "| 网卡 ({}) | {} · {} · `{}` |",
            n.name, n.description, n.speed_label, n.mac_address
        ));
    }

    (plain.join("\n"), md.join("\n"))
}

pub fn get_hardware_specs() -> AppResult<HardwareSpecSheet> {
    let (computer_name, os_name, os_version, os_build, reg_vendor, reg_board, reg_cpu) =
        system_info::os_and_hardware();
    let (mem_total, _, _) = system_info::memory_info();

    let ps = r#"
$os = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue | Select-Object -First 1
$cpu = Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1
$bb = Get-CimInstance Win32_BaseBoard -ErrorAction SilentlyContinue | Select-Object -First 1
$bios = Get-CimInstance Win32_BIOS -ErrorAction SilentlyContinue | Select-Object -First 1

$rams = @(Get-CimInstance Win32_PhysicalMemory -ErrorAction SilentlyContinue | ForEach-Object {
  [pscustomobject]@{
    slot = [string]$_.DeviceLocator
    mfg  = ([string]$_.Manufacturer).Trim()
    part = ([string]$_.PartNumber).Trim()
    cap  = [uint64]$_.Capacity
    spd  = [uint32]($(if ($_.ConfiguredClockSpeed) { $_.ConfiguredClockSpeed } else { $_.Speed }))
    typ  = [uint32]$_.SMBIOSMemoryType
  }
})

# Read 64-bit VRAM sizes from registry to bypass Win32_VideoController 4GB UInt32 overflow
$vramMap = @{}
try {
  Get-ItemProperty 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object {
    $desc = [string]$_.DriverDesc
    $qw = $_.'HardwareInformation.qwMemorySize'
    if ($desc -and $qw -is [long] -and $qw -gt 0) {
      $vramMap[$desc.ToLower()] = [uint64]$qw
    } elseif ($desc -and $_.'HardwareInformation.MemorySize' -is [byte[]]) {
      $b = $_.'HardwareInformation.MemorySize'
      if ($b.Length -ge 4) { $vramMap[$desc.ToLower()] = [uint64][BitConverter]::ToUInt32($b, 0) }
    }
  }
} catch {}

$gpus = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object {
  $n = ([string]$_.Name).Trim()
  $vram = [uint64]0
  if ($vramMap.ContainsKey($n.ToLower())) { $vram = $vramMap[$n.ToLower()] }
  elseif ($_.AdapterRAM) { $vram = [uint64]$_.AdapterRAM }
  $res = if ($_.CurrentHorizontalResolution -and $_.CurrentVerticalResolution) {
    "$($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) @ $($_.CurrentRefreshRate)Hz"
  } else { '' }
  $dd = if ($_.DriverDate) { try { ([datetime]$_.DriverDate).ToString('yyyy-MM-dd') } catch { '' } } else { '' }
  [pscustomobject]@{
    name = $n
    drv  = [string]$_.DriverVersion
    date = $dd
    vram = $vram
    res  = $res
  }
})

function Decode-WmiChars($arr) {
  if (-not $arr) { return '' }
  $chars = @($arr | Where-Object { $_ -gt 0 } | ForEach-Object { [char]$_ })
  return (-join $chars).Trim()
}

$mons = @()
try {
  $mons = @(Get-CimInstance -Namespace root\wmi -ClassName WmiMonitorID -ErrorAction Stop | ForEach-Object {
    [pscustomobject]@{
      mfg   = Decode-WmiChars $_.ManufacturerName
      model = Decode-WmiChars $_.UserFriendlyName
      year  = [int]$_.YearOfManufacture
    }
  })
} catch {}

$disks = @()
try {
  $disks = @(Get-PhysicalDisk -ErrorAction Stop | ForEach-Object {
    [pscustomobject]@{
      model = ([string]$_.FriendlyName).Trim()
      size  = [uint64]$_.Size
      iface = [string]$_.BusType
      media = [string]$_.MediaType
      fw    = ([string]$_.FirmwareVersion).Trim()
    }
  })
} catch {
  $disks = @(Get-CimInstance Win32_DiskDrive -ErrorAction SilentlyContinue | ForEach-Object {
    [pscustomobject]@{
      model = ([string]$_.Model).Trim()
      size  = [uint64]$_.Size
      iface = [string]$_.InterfaceType
      media = [string]$_.MediaType
      fw    = ([string]$_.FirmwareRevision).Trim()
    }
  })
}

$nics = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | ForEach-Object {
  [pscustomobject]@{
    name = [string]$_.Name
    desc = ([string]$_.InterfaceDescription).Trim()
    mac  = [string]$_.MacAddress
    spd  = [string]$_.LinkSpeed
    st   = [string]$_.Status
  }
})

$instDate = ''
if ($os -and $os.InstallDate) { try { $instDate = ([datetime]$os.InstallDate).ToString('yyyy-MM-dd') } catch {} }
$biosDate = ''
if ($bios -and $bios.ReleaseDate) { try { $biosDate = ([datetime]$bios.ReleaseDate).ToString('yyyy-MM-dd') } catch {} }

[pscustomobject]@{
  arch = if ($os) { [string]$os.OSArchitecture } else { '64-bit' }
  installDate = $instDate
  cpuName = if ($cpu) { ([string]$cpu.Name).Trim() } else { '' }
  cpuCores = if ($cpu) { [uint32]$cpu.NumberOfCores } else { 0 }
  cpuThreads = if ($cpu) { [uint32]$cpu.NumberOfLogicalProcessors } else { 0 }
  cpuMaxMhz = if ($cpu) { [uint32]$cpu.MaxClockSpeed } else { 0 }
  boardVendor = if ($bb) { ([string]$bb.Manufacturer).Trim() } else { '' }
  boardProduct = if ($bb) { ([string]$bb.Product).Trim() } else { '' }
  biosVendor = if ($bios) { ([string]$bios.Manufacturer).Trim() } else { '' }
  biosVersion = if ($bios) { ([string]$bios.SMBIOSBIOSVersion).Trim() } else { '' }
  biosDate = $biosDate
  rams = $rams
  gpus = $gpus
  mons = $mons
  disks = $disks
  nics = $nics
} | ConvertTo-Json -Compress -Depth 4
"#;

    let out = win_util::run_powershell_utf8(ps)?;
    let v: Value = serde_json::from_str(out.stdout.trim())
        .map_err(|e| AppError::System(format!("解析硬件配置单失败: {e}")))?;

    let to_arr = |field: &str| -> Vec<Value> {
        match &v[field] {
            Value::Array(a) => a.clone(),
            o @ Value::Object(_) => vec![o.clone()],
            _ => vec![],
        }
    };

    let ram_modules: Vec<RamModuleSpec> = to_arr("rams")
        .into_iter()
        .map(|r| {
            let mfg = r["mfg"].as_str().unwrap_or("").trim();
            RamModuleSpec {
                slot: r["slot"].as_str().unwrap_or("DIMM").trim().to_string(),
                manufacturer: if mfg.is_empty() || mfg.eq_ignore_ascii_case("unknown") {
                    "未知厂商".into()
                } else {
                    mfg.to_string()
                },
                part_number: r["part"].as_str().unwrap_or("").trim().to_string(),
                capacity_bytes: r["cap"].as_u64().unwrap_or(0),
                speed_mhz: r["spd"].as_u64().unwrap_or(0) as u32,
                memory_type: memory_type_label(r["typ"].as_u64().unwrap_or(0) as u32).into(),
            }
        })
        .collect();

    let gpus: Vec<GpuSpecItem> = to_arr("gpus")
        .into_iter()
        .map(|g| {
            let name = g["name"].as_str().unwrap_or("").trim().to_string();
            let lower = name.to_ascii_lowercase();
            let is_virtual = lower.contains("virtual")
                || lower.contains("idd")
                || lower.contains("oray")
                || lower.contains("gameviewer")
                || lower.contains("parsec")
                || lower.contains("todesk")
                || lower.contains("sunlogin")
                || lower.contains("spacedesk")
                || lower.contains("basic display");
            let vram = g["vram"].as_u64().unwrap_or(0);
            let vram_text = if vram >= 1024 * 1024 * 1024 {
                format!("{:.0} GB 显存", vram as f64 / (1024.0 * 1024.0 * 1024.0))
            } else if vram >= 1024 * 1024 {
                format!("{} MB 显存", vram / (1024 * 1024))
            } else if is_virtual {
                "虚拟显示驱动".into()
            } else {
                "共享系统内存".into()
            };
            GpuSpecItem {
                name,
                driver_version: g["drv"].as_str().unwrap_or("").to_string(),
                driver_date: g["date"].as_str().unwrap_or("").to_string(),
                vram_text,
                resolution: g["res"].as_str().unwrap_or("").to_string(),
                is_virtual,
            }
        })
        .collect();

    let monitors: Vec<MonitorSpecItem> = to_arr("mons")
        .into_iter()
        .filter_map(|m| {
            let mfg = m["mfg"].as_str().unwrap_or("").trim().to_string();
            let model = m["model"].as_str().unwrap_or("").trim().to_string();
            if mfg.is_empty() && model.is_empty() {
                return None;
            }
            let year = m["year"].as_u64().filter(|&y| y >= 1995 && y <= 2100).map(|y| y as u32);
            Some(MonitorSpecItem {
                manufacturer: mfg,
                model: if model.is_empty() { "标准显示器".into() } else { model },
                year,
                resolution: String::new(),
            })
        })
        .collect();

    let disks: Vec<DiskSpecItem> = to_arr("disks")
        .into_iter()
        .map(|d| DiskSpecItem {
            model: d["model"].as_str().unwrap_or("未知硬盘").trim().to_string(),
            size_bytes: d["size"].as_u64().unwrap_or(0),
            interface_type: d["iface"].as_str().unwrap_or("").to_string(),
            media_type: d["media"].as_str().unwrap_or("").to_string(),
            firmware: d["fw"].as_str().unwrap_or("").to_string(),
        })
        .collect();

    let nics: Vec<NicSpecItem> = to_arr("nics")
        .into_iter()
        .map(|n| NicSpecItem {
            name: n["name"].as_str().unwrap_or("").to_string(),
            description: n["desc"].as_str().unwrap_or("").to_string(),
            mac_address: n["mac"].as_str().unwrap_or("").to_string(),
            speed_label: n["spd"].as_str().unwrap_or("").to_string(),
            status: n["st"].as_str().unwrap_or("").to_string(),
        })
        .collect();

    let cpu_name = v["cpuName"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(reg_cpu);
    let board_vendor = v["boardVendor"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(reg_vendor);
    let board_product = v["boardProduct"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(reg_board);

    let sum_ram: u64 = ram_modules.iter().map(|m| m.capacity_bytes).sum();
    let total_ram_bytes = if sum_ram > 0 { sum_ram } else { mem_total };

    let mut sheet = HardwareSpecSheet {
        generated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        computer_name,
        os_name,
        os_version,
        os_build,
        os_arch: v["arch"].as_str().unwrap_or("64-bit").to_string(),
        install_date: v["installDate"].as_str().unwrap_or("").to_string(),
        cpu_name,
        cpu_cores: v["cpuCores"].as_u64().unwrap_or(0) as u32,
        cpu_threads: v["cpuThreads"].as_u64().unwrap_or(0) as u32,
        cpu_max_mhz: v["cpuMaxMhz"].as_u64().unwrap_or(0) as u32,
        board_vendor,
        board_product,
        bios_vendor: v["biosVendor"].as_str().unwrap_or("").to_string(),
        bios_version: v["biosVersion"].as_str().unwrap_or("").to_string(),
        bios_date: v["biosDate"].as_str().unwrap_or("").to_string(),
        total_ram_bytes,
        ram_modules,
        gpus,
        monitors,
        disks,
        nics,
        plain_text: String::new(),
        markdown_text: String::new(),
    };
    let (plain, md) = format_spec_texts(&sheet);
    sheet.plain_text = plain;
    sheet.markdown_text = md;
    Ok(sheet)
}

// ==================== One-Click Comprehensive Health Check (Strictly On-Demand) ====================

fn check_restore_point_readonly() -> (String, String, String, String) {
    let ps = r#"
try {
  $rp = Get-CimInstance -Namespace root/default -ClassName SystemRestore -ErrorAction Stop |
    Sort-Object SequenceNumber -Descending | Select-Object -First 1
  if ($rp) {
    $dt = [System.Management.ManagementDateTimeConverter]::ToDateTime($rp.CreationTime)
    $days = [int]((Get-Date) - $dt).TotalDays
    [pscustomobject]@{ ok=$true; exists=$true; days=$days; date=$dt.ToString('yyyy-MM-dd HH:mm'); desc=[string]$rp.Description } | ConvertTo-Json -Compress
  } else {
    [pscustomobject]@{ ok=$true; exists=$false } | ConvertTo-Json -Compress
  }
} catch {
  [pscustomobject]@{ ok=$false; err='need_admin' } | ConvertTo-Json -Compress
}
"#;
    if let Ok(out) = win_util::run_powershell_utf8(ps) {
        if let Ok(v) = serde_json::from_str::<Value>(out.stdout.trim()) {
            if v["ok"].as_bool() == Some(true) {
                if v["exists"].as_bool() == Some(true) {
                    let days = v["days"].as_i64().unwrap_or(0).max(0);
                    let date = v["date"].as_str().unwrap_or("");
                    let desc = v["desc"].as_str().unwrap_or("");
                    if days > 30 {
                        return (
                            "warn".into(),
                            "建议更新".into(),
                            format!("最近一次系统还原点已过去 {days} 天"),
                            format!("上次备份：{date}（{desc}）。建议在做重大系统改动前顺手新建一个还原点。"),
                        );
                    }
                    return (
                        "ok".into(),
                        "正常".into(),
                        format!("{days} 天前已创建系统还原点"),
                        format!("最近还原点：{date}（{desc}）。"),
                    );
                }
                return (
                    "warn".into(),
                    "未备份".into(),
                    "未检测到 Windows 系统还原点".into(),
                    "可在「审计与快照回滚」中一键创建系统还原点，作为重大改动的兜底后悔药。".into(),
                );
            }
        }
    }
    (
        "info".into(),
        "需管理员查看".into(),
        "非管理员状态下 Windows 默认隐藏还原点列表".into(),
        "本次体检不会弹出 UAC；如需新建还原点，可前往「审计与快照回滚」。".into(),
    )
}

pub fn run_health_check(include_winget: bool) -> AppResult<HealthCheckReport> {
    let started = Instant::now();

    let (startup_res, caches_res, drivers_res, disk_res, crash_res, rp_res, winget_res) =
        std::thread::scope(|s| {
            let h_start = s.spawn(|| startup::list_startup_items(false));
            let h_cache = s.spawn(hardware::scan_app_caches);
            let h_drv = s.spawn(software::list_driver_store);
            let h_disk = s.spawn(hardware::get_disk_health);
            let h_crash = s.spawn(|| sys_repair::read_crash_logs(30));
            let h_rp = s.spawn(check_restore_point_readonly);
            let h_wg = if include_winget {
                Some(s.spawn(software::list_winget_upgrades))
            } else {
                None
            };
            (
                h_start.join().ok().and_then(Result::ok),
                h_cache.join().ok().and_then(Result::ok),
                h_drv.join().ok().and_then(Result::ok),
                h_disk.join().ok().and_then(Result::ok),
                h_crash.join().ok().and_then(Result::ok),
                h_rp.join().unwrap_or_else(|_| {
                    ("info".into(), "跳过".into(), "未能检查还原点".into(), String::new())
                }),
                h_wg.and_then(|h| h.join().ok().and_then(Result::ok)),
            )
        });

    let mut items = Vec::new();
    let mut total_reclaimable = 0u64;
    let mut safe_cache_ids = Vec::new();
    let mut safe_cache_bytes = 0u64;

    // 1. Startup items
    if let Some(st) = startup_res {
        if st.broken_count > 0 {
            items.push(HealthCheckItem {
                id: "hc_startup_broken".into(),
                category: "开机速度".into(),
                title: "失效的开机自启动项".into(),
                status: "warn".into(),
                status_label: format!("{} 项失效", st.broken_count),
                summary: format!(
                    "发现 {} 个目标程序已不存在的僵尸启动项（当前共启用 {} 项）",
                    st.broken_count, st.enabled_count
                ),
                detail: "清理失效启动项可避免开机时系统无效寻址与报错提示。".into(),
                action_label: Some("去清理自启动".into()),
                target_route: Some("startup".into()),
                target_tab: None,
                reclaimable_bytes: 0,
            });
        } else if st.enabled_count >= 15 {
            items.push(HealthCheckItem {
                id: "hc_startup_many".into(),
                category: "开机速度".into(),
                title: "开机自启动项偏多".into(),
                status: "warn".into(),
                status_label: format!("已启用 {} 项", st.enabled_count),
                summary: format!("当前有 {} 个程序随开机启动，未发现失效残留。", st.enabled_count),
                detail: "建议检查并软禁用不常用的软件自启，减少开机后 CPU 与内存争抢。".into(),
                action_label: Some("去精简自启动".into()),
                target_route: Some("startup".into()),
                target_tab: None,
                reclaimable_bytes: 0,
            });
        } else {
            items.push(HealthCheckItem {
                id: "hc_startup_ok".into(),
                category: "开机速度".into(),
                title: "开机自启动状态良好".into(),
                status: "ok".into(),
                status_label: "正常".into(),
                summary: format!("共启用 {} 个启动项，0 个失效残留。", st.enabled_count),
                detail: "所有自启目标路径均有效。".into(),
                action_label: Some("查看自启动".into()),
                target_route: Some("startup".into()),
                target_tab: None,
                reclaimable_bytes: 0,
            });
        }
    }

    // 2. App & system caches
    if let Some(caches) = caches_res {
        let total_clean: u64 = caches
            .iter()
            .filter(|c| c.can_clean)
            .map(|c| c.size_bytes)
            .sum();
        for c in &caches {
            if c.can_clean && c.safe_default && !c.needs_elevation && c.size_bytes > 0 {
                safe_cache_ids.push(c.id.clone());
                safe_cache_bytes = safe_cache_bytes.saturating_add(c.size_bytes);
            }
        }
        total_reclaimable = total_reclaimable.saturating_add(total_clean);
        let non_empty_count = caches.iter().filter(|c| c.can_clean && c.size_bytes > 1024 * 1024).count();
        let status = if total_clean >= 2 * 1024 * 1024 * 1024 {
            "warn"
        } else {
            "ok"
        };
        items.push(HealthCheckItem {
            id: "hc_caches".into(),
            category: "空间清理".into(),
            title: "应用与系统缓存".into(),
            status: status.into(),
            status_label: if total_clean >= 1024 * 1024 {
                fmt_bytes_human(total_clean)
            } else {
                "很干净".into()
            },
            summary: format!(
                "可清理缓存总计 {}（{non_empty_count} 项超过 1 MB，其中免管理员安全项 {}）",
                fmt_bytes_human(total_clean),
                fmt_bytes_human(safe_cache_bytes)
            ),
            detail: "不包含微信/QQ 聊天记录、本地 AI 模型权重或 WSL 虚拟磁盘等个人数据。".into(),
            action_label: Some("去勾选清理".into()),
            target_route: Some("hardware".into()),
            target_tab: Some("caches".into()),
            reclaimable_bytes: total_clean,
        });
    }

    // 3. Unused DriverStore old drivers
    if let Some(drv) = drivers_res {
        total_reclaimable = total_reclaimable.saturating_add(drv.reclaimable_bytes);
        let status = if drv.reclaimable_bytes >= 1024 * 1024 * 1024 || drv.unused_count >= 10 {
            "warn"
        } else {
            "ok"
        };
        items.push(HealthCheckItem {
            id: "hc_drivers".into(),
            category: "空间清理".into(),
            title: "旧版驱动安装包残留".into(),
            status: status.into(),
            status_label: if drv.unused_count > 0 {
                format!("{} 个 ({})", drv.unused_count, fmt_bytes_human(drv.reclaimable_bytes))
            } else {
                "无残留".into()
            },
            summary: if drv.unused_count > 0 {
                format!(
                    "DriverStore 中有 {} 个未被当前硬件使用的旧驱动包，约占 {}",
                    drv.unused_count,
                    fmt_bytes_human(drv.reclaimable_bytes)
                )
            } else {
                "未发现未使用的旧版第三方驱动包。".into()
            },
            detail: "正在使用的驱动已硬锁定保护，清理前也可以先一键备份全部驱动。".into(),
            action_label: Some("管理驱动包".into()),
            target_route: Some("software".into()),
            target_tab: Some("drivers".into()),
            reclaimable_bytes: drv.reclaimable_bytes,
        });
    }

    // 4. Disk SMART & C: free space
    if let Some(dk) = disk_res {
        let unhealthy: Vec<String> = dk
            .physical_disks
            .iter()
            .filter(|d| {
                !d.health_status.eq_ignore_ascii_case("healthy")
                    || d.temperature_c.unwrap_or(0) >= 68
                    || d.wear_percent.unwrap_or(0) >= 85
            })
            .map(|d| {
                format!(
                    "{}（{}，温度 {}，损耗 {}）",
                    d.friendly_name,
                    d.health_label,
                    d.temperature_c.map(|t| format!("{t}°C")).unwrap_or_else(|| "-".into()),
                    d.wear_percent.map(|w| format!("{w}%")).unwrap_or_else(|| "-".into())
                )
            })
            .collect();
        if !unhealthy.is_empty() {
            items.push(HealthCheckItem {
                id: "hc_smart".into(),
                category: "硬件健康".into(),
                title: "硬盘 SMART 异常或偏热".into(),
                status: "danger".into(),
                status_label: "需关注".into(),
                summary: unhealthy.join("；"),
                detail: "请及时备份重要数据，并检查机箱风道或 NVMe 散热片。".into(),
                action_label: Some("查看 SMART".into()),
                target_route: Some("hardware".into()),
                target_tab: Some("smart".into()),
                reclaimable_bytes: 0,
            });
        } else {
            let max_temp = dk
                .physical_disks
                .iter()
                .filter_map(|d| d.temperature_c)
                .max();
            items.push(HealthCheckItem {
                id: "hc_smart".into(),
                category: "硬件健康".into(),
                title: "硬盘 SMART 健康良好".into(),
                status: "ok".into(),
                status_label: max_temp.map(|t| format!("健康 · {t}°C")).unwrap_or_else(|| "健康".into()),
                summary: format!("已检测 {} 块物理硬盘，健康状态均为正常。", dk.physical_disks.len()),
                detail: "无异常温度或高损耗告警。".into(),
                action_label: Some("查看硬盘".into()),
                target_route: Some("hardware".into()),
                target_tab: Some("smart".into()),
                reclaimable_bytes: 0,
            });
        }

        if let Some(c_vol) = dk
            .volumes
            .iter()
            .find(|v| v.drive_letter.eq_ignore_ascii_case("C"))
        {
            let low_danger = c_vol.free_bytes < 15 * 1024 * 1024 * 1024 || c_vol.used_percent >= 92;
            let low_warn = c_vol.free_bytes < 35 * 1024 * 1024 * 1024 || c_vol.used_percent >= 85;
            items.push(HealthCheckItem {
                id: "hc_c_space".into(),
                category: "空间清理".into(),
                title: "C 盘剩余可用空间".into(),
                status: if low_danger {
                    "danger"
                } else if low_warn {
                    "warn"
                } else {
                    "ok"
                }
                .into(),
                status_label: format!("剩余 {}", fmt_bytes_human(c_vol.free_bytes)),
                summary: format!(
                    "C 盘已用 {}%（总容量 {}，可用 {}）",
                    c_vol.used_percent,
                    fmt_bytes_human(c_vol.total_bytes),
                    fmt_bytes_human(c_vol.free_bytes)
                ),
                detail: if low_warn {
                    "SSD 建议保留至少 15% 可用空间以维持主控写入性能与系统更新顺利。".into()
                } else {
                    "系统盘剩余空间充裕。".into()
                },
                action_label: Some("分析大文件".into()),
                target_route: Some("hardware".into()),
                target_tab: Some("space".into()),
                reclaimable_bytes: 0,
            });
        }
    }

    // 5. Recent 30-day crashes / BSOD
    if let Some(cr) = crash_res {
        let status = if cr.bsod_count > 0 || cr.hardware_err_count > 0 {
            "danger"
        } else if cr.power_loss_count > 0 || cr.gpu_reset_count > 0 {
            "warn"
        } else {
            "ok"
        };
        items.push(HealthCheckItem {
            id: "hc_crash".into(),
            category: "系统稳定".into(),
            title: "近 30 天蓝屏与异常崩溃".into(),
            status: status.into(),
            status_label: if cr.bsod_count > 0 {
                format!("{} 次蓝屏", cr.bsod_count)
            } else if cr.gpu_reset_count > 0 {
                format!("{} 次显卡重置", cr.gpu_reset_count)
            } else if cr.power_loss_count > 0 {
                format!("{} 次异常断电", cr.power_loss_count)
            } else {
                "稳定".into()
            },
            summary: cr.summary_text,
            detail: format!("Minidump 目录现存 {} 个转储文件。", cr.dump_files.len()),
            action_label: Some("查看崩溃解读".into()),
            target_route: Some("audit".into()),
            target_tab: Some("crash".into()),
            reclaimable_bytes: 0,
        });
    }

    // 6. Restore point
    items.push(HealthCheckItem {
        id: "hc_restore_point".into(),
        category: "安全兜底".into(),
        title: "Windows 系统还原点".into(),
        status: rp_res.0,
        status_label: rp_res.1,
        summary: rp_res.2,
        detail: rp_res.3,
        action_label: Some("前往备份".into()),
        target_route: Some("audit".into()),
        target_tab: Some("logs".into()),
        reclaimable_bytes: 0,
    });

    // 7. Optional WinGet upgrades
    if let Some(upgs) = winget_res {
        items.push(HealthCheckItem {
            id: "hc_winget".into(),
            category: "软件更新".into(),
            title: "可升级的已安装软件 (WinGet)".into(),
            status: if upgs.is_empty() { "ok" } else { "info" }.into(),
            status_label: if upgs.is_empty() {
                "已是最新".into()
            } else {
                format!("{} 个可升级", upgs.len())
            },
            summary: if upgs.is_empty() {
                "通过 WinGet 托管的软件目前均为最新版本。".into()
            } else {
                let sample: Vec<&str> = upgs.iter().take(4).map(|u| u.name.as_str()).collect();
                format!(
                    "检测到 {} 个软件有新版本（含 {} 等）。",
                    upgs.len(),
                    sample.join("、")
                )
            },
            detail: "更新非强制，按需前往软件页勾选升级即可。".into(),
            action_label: Some("去升级软件".into()),
            target_route: Some("software".into()),
            target_tab: Some("apps".into()),
            reclaimable_bytes: 0,
        });
    }

    // Sort: danger -> warn -> info -> ok
    let rank = |s: &str| match s {
        "danger" => 0,
        "warn" => 1,
        "info" => 2,
        _ => 3,
    };
    items.sort_by_key(|i| rank(&i.status));

    let ok_count = items.iter().filter(|i| i.status == "ok").count();
    let warn_count = items.iter().filter(|i| i.status == "warn").count();
    let danger_count = items.iter().filter(|i| i.status == "danger").count();
    let info_count = items.iter().filter(|i| i.status == "info").count();

    Ok(HealthCheckReport {
        scanned_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        ok_count,
        warn_count,
        danger_count,
        info_count,
        total_reclaimable_bytes: total_reclaimable,
        safe_cache_ids,
        safe_cache_bytes,
        winget_checked: include_winget,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_formatter_generates_plain_and_markdown() {
        let s = HardwareSpecSheet {
            generated_at: "2026-12-07 16:00:00".into(),
            computer_name: "DESKTOP-TEST".into(),
            os_name: "Windows 11 Pro".into(),
            os_version: "24H2".into(),
            os_build: "26300".into(),
            os_arch: "64-bit".into(),
            install_date: "2026-01-01".into(),
            cpu_name: "Intel Core Ultra 9 285K".into(),
            cpu_cores: 24,
            cpu_threads: 24,
            cpu_max_mhz: 3700,
            board_vendor: "ASUSTeK".into(),
            board_product: "TUF GAMING Z890-PLUS WIFI".into(),
            bios_vendor: "AMI".into(),
            bios_version: "1203".into(),
            bios_date: "2025-06-01".into(),
            total_ram_bytes: 32 * 1024 * 1024 * 1024,
            ram_modules: vec![],
            gpus: vec![],
            monitors: vec![],
            disks: vec![],
            nics: vec![],
            plain_text: String::new(),
            markdown_text: String::new(),
        };
        let (plain, md) = format_spec_texts(&s);
        assert!(plain.contains("Intel Core Ultra 9 285K"));
        assert!(md.contains("| 处理器 | Intel Core Ultra 9 285K"));
    }
}
