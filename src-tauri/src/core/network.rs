use std::collections::HashMap;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::PathBuf;

use serde_json::{json, Value};
use uuid::Uuid;

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::power;
use crate::core::store::Store;
use crate::core::types::{
    ActionPreview, ActionSpec, ElevatedCommand, FirewallRuleInfo, FirewallSummary, HostsGroup,
    HostsInfo, HostsRuleLine, NetAdapterInfo, NetworkSnapshot, PortEntry, RegHive, RiskLevel,
    SystemProxyInfo, WolTarget,
};
use crate::core::win_util::{ps_quote, run_hidden_oem, run_powershell_utf8};

const WOL_TARGETS_KV: &str = "wol_saved_targets";
const MAX_HOSTS_BYTES: usize = 1024 * 1024;
const ALLOWED_WOL_KEYWORDS: &[&str] = &[
    "*WakeOnMagicPacket",
    "*WakeOnPattern",
    "WakeOnMagicPacketFromS5",
    "*EEE",
];
const PROTECTED_PROCS: &[&str] = &[
    "system",
    "idle",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "memory compression",
    "explorer.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "audiodg.exe",
];

pub fn hosts_file_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

pub fn parse_mac_bytes(mac: &str) -> AppResult<[u8; 6]> {
    let hex: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return Err(AppError::InvalidInput(
            "MAC 地址格式无效，应为 6 组十六进制（例如 00-11-22-33-44-55）".into(),
        ));
    }
    let mut out = [0u8; 6];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| AppError::InvalidInput("MAC 地址解析失败".into()))?;
    }
    Ok(out)
}

pub fn format_mac(bytes: &[u8; 6]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join("-")
}

pub fn build_wol_magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut pkt = [0u8; 102];
    pkt[..6].fill(0xFF);
    for i in 0..16 {
        let start = 6 + i * 6;
        pkt[start..start + 6].copy_from_slice(&mac);
    }
    pkt
}

pub fn send_wol_magic_packet(mac: &str, broadcast: &str, port: u16) -> AppResult<String> {
    let mac_bytes = parse_mac_bytes(mac)?;
    let addr: Ipv4Addr = if broadcast.trim().is_empty() {
        Ipv4Addr::BROADCAST
    } else {
        broadcast
            .trim()
            .parse()
            .map_err(|_| AppError::InvalidInput("广播 IPv4 地址格式无效".into()))?
    };
    let port = if port == 0 { 9 } else { port };
    let pkt = build_wol_magic_packet(mac_bytes);
    let sock = UdpSocket::bind("0.0.0.0:0")
        .map_err(|e| AppError::System(format!("创建 UDP 套接字失败: {e}")))?;
    sock.set_broadcast(true)
        .map_err(|e| AppError::System(format!("开启 UDP 广播权限失败: {e}")))?;
    sock.send_to(&pkt, (addr, port))
        .map_err(|e| AppError::System(format!("发送 WOL 魔术包失败: {e}")))?;
    Ok(format_mac(&mac_bytes))
}

pub fn parse_hosts_groups(content: &str) -> Vec<HostsGroup> {
    let mut groups: Vec<HostsGroup> = Vec::new();
    let mut current_name = "默认规则".to_string();
    let mut current_rules: Vec<HostsRuleLine> = Vec::new();

    let flush = |groups: &mut Vec<HostsGroup>, name: &str, rules: &mut Vec<HostsRuleLine>| {
        if !rules.is_empty() || name != "默认规则" {
            groups.push(HostsGroup {
                name: name.to_string(),
                rules: std::mem::take(rules),
            });
        }
    };

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# === [PCControl:") {
            if let Some(end) = rest.find(']') {
                flush(&mut groups, &current_name, &mut current_rules);
                current_name = rest[..end].trim().to_string();
                if current_name.is_empty() {
                    current_name = "未命名分组".into();
                }
                continue;
            }
        }
        let (enabled, body) = if let Some(after) = trimmed.strip_prefix('#') {
            (false, after.trim())
        } else {
            (true, trimmed)
        };
        let (mapping, comment) = match body.find('#') {
            Some(idx) => (body[..idx].trim(), body[idx + 1..].trim().to_string()),
            None => (body, String::new()),
        };
        let mut parts = mapping.split_whitespace();
        let Some(ip) = parts.next() else {
            continue;
        };
        let Some(host) = parts.next() else {
            continue;
        };
        // Only treat lines whose first token looks like a valid IPv4 or IPv6 literal as rules.
        if ip.parse::<std::net::IpAddr>().is_err() {
            continue;
        }
        let host_rest: Vec<&str> = std::iter::once(host).chain(parts).collect();
        current_rules.push(HostsRuleLine {
            ip: ip.to_string(),
            host: host_rest.join(" "),
            comment,
            enabled,
        });
    }
    flush(&mut groups, &current_name, &mut current_rules);
    groups
}

pub fn render_hosts_groups(groups: &[HostsGroup]) -> String {
    let mut lines = vec![
        "# Managed by PC Control (rollback snapshots saved automatically in SQLite)".to_string(),
        "# Standard Windows hosts file".to_string(),
        String::new(),
    ];
    for g in groups {
        let safe_name = g.name.replace(['\r', '\n', ']'], "").trim().to_string();
        if !safe_name.is_empty() && safe_name != "默认规则" {
            lines.push(format!("# === [PCControl:{safe_name}] ==="));
        }
        for r in &g.rules {
            let ip = r.ip.trim();
            let host = r.host.trim();
            if ip.is_empty() || host.is_empty() {
                continue;
            }
            let prefix = if r.enabled { "" } else { "# " };
            let cmt = r.comment.trim();
            if cmt.is_empty() {
                lines.push(format!("{prefix}{ip}\t{host}"));
            } else {
                lines.push(format!("{prefix}{ip}\t{host}\t# {cmt}"));
            }
        }
        lines.push(String::new());
    }
    lines.join("\r\n")
}

fn read_system_proxy() -> SystemProxyInfo {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let sub = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        let enabled = reg::read_dword(RegHive::Hkcu, sub, "ProxyEnable", false).unwrap_or(0) != 0;
        let server = reg::read_string(RegHive::Hkcu, sub, "ProxyServer", false)
            .map(|(s, _)| s)
            .unwrap_or_default();
        let override_list = reg::read_string(RegHive::Hkcu, sub, "ProxyOverride", false)
            .map(|(s, _)| s)
            .unwrap_or_default();
        SystemProxyInfo {
            enabled,
            server,
            override_list,
        }
    }
    #[cfg(not(windows))]
    {
        SystemProxyInfo {
            enabled: false,
            server: String::new(),
            override_list: String::new(),
        }
    }
}

fn read_rdp_info() -> (bool, u32) {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let deny = reg::read_dword(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\Terminal Server",
            "fDenyTSConnections",
            false,
        )
        .unwrap_or(1);
        let port = reg::read_dword(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp",
            "PortNumber",
            false,
        )
        .unwrap_or(3389);
        (deny == 0, port)
    }
    #[cfg(not(windows))]
    {
        (false, 3389)
    }
}

fn load_wol_targets(store: &Store) -> Vec<WolTarget> {
    store
        .get_kv(WOL_TARGETS_KV)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<WolTarget>>(&raw).ok())
        .unwrap_or_default()
}

fn save_wol_targets(store: &Store, targets: &[WolTarget]) -> AppResult<()> {
    let raw = serde_json::to_string(targets)?;
    store.set_kv(WOL_TARGETS_KV, &raw)
}

fn classify_adapter_type(name: &str, desc: &str) -> String {
    let hay = format!("{name} {desc}").to_lowercase();
    if hay.contains("bluetooth") || name.contains("蓝牙") {
        "蓝牙网络".into()
    } else if hay.contains("wi-fi")
        || hay.contains("wifi")
        || hay.contains("wireless")
        || hay.contains("wlan")
        || name.contains("无线")
    {
        "无线网卡".into()
    } else if hay.contains("tap")
        || hay.contains("tun")
        || hay.contains("virtual")
        || hay.contains("hyper-v")
        || hay.contains("wsl")
        || hay.contains("vethernet")
        || hay.contains("vmware")
        || hay.contains("tailscale")
        || hay.contains("wireguard")
        || hay.contains("zerotier")
        || hay.contains("wintun")
        || hay.contains("verykuai")
    {
        "虚拟网卡".into()
    } else {
        "有线网卡".into()
    }
}

fn query_listening_ports() -> Vec<PortEntry> {
    // Pure Win32 ToolHelp32 PID->name map (~2 ms, 0 MB child RAM) running in parallel with `netstat -ano`.
    let (netstat_out, name_by_pid) = std::thread::scope(|s| {
        let h_procs = s.spawn(|| {
            crate::core::win_util::list_processes_basic(false)
                .into_iter()
                .map(|p| (p.pid, p.name))
                .collect::<HashMap<u32, String>>()
        });
        let ns = match run_hidden_oem("netstat.exe", &["-ano"]) {
            Ok(o) if o.code == 0 => o.stdout,
            _ => String::new(),
        };
        (ns, h_procs.join().unwrap_or_default())
    });
    if netstat_out.is_empty() {
        return vec![];
    }

    let mut path_cache: HashMap<u32, Option<String>> = HashMap::new();
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in netstat_out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let proto = cols[0].to_uppercase();
        if proto != "TCP" && proto != "UDP" {
            continue;
        }
        let (state, pid_str) = if proto == "TCP" {
            if cols.len() < 5 {
                continue;
            }
            if cols[3] != "LISTENING" {
                continue;
            }
            ("LISTENING".to_string(), cols[4])
        } else {
            ("UDP".to_string(), cols[3])
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let local = cols[1];
        let Some(colon) = local.rfind(':') else {
            continue;
        };
        let Ok(port) = local[colon + 1..].parse::<u16>() else {
            continue;
        };
        let addr = local[..colon].to_string();
        if !seen.insert((proto.clone(), port, pid)) {
            continue;
        }
        let (pname, exe) = if pid == 0 {
            ("System Idle".into(), None)
        } else if pid == 4 {
            ("System".into(), None)
        } else {
            let nm = name_by_pid
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| format!("PID {pid}"));
            let pt = path_cache
                .entry(pid)
                .or_insert_with(|| crate::core::win_util::query_process_exe_path(pid))
                .clone();
            (nm, pt)
        };
        let lower = pname.to_lowercase();
        let is_protected = pid <= 4
            || pid == std::process::id()
            || PROTECTED_PROCS.iter().any(|&p| p == lower);

        entries.push(PortEntry {
            protocol: proto,
            local_addr: addr,
            local_port: port,
            state,
            pid,
            process_name: pname,
            exe_path: exe,
            is_protected,
        });
    }
    entries.sort_by(|a, b| a.local_port.cmp(&b.local_port).then(a.protocol.cmp(&b.protocol)));
    entries
}

pub fn get_network_snapshot(store: &Store, include_ports: bool) -> AppResult<NetworkSnapshot> {
    // Batch CIM queries ONCE outside the loop (eliminates N*4 roundtrips) and run ports/WOL/hosts concurrently.
    let script = r#"
$ipMap = @{}
Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object {
  $k = [uint32]$_.InterfaceIndex
  if (-not $ipMap.ContainsKey($k)) { $ipMap[$k] = [System.Collections.Generic.List[string]]::new() }
  $ipMap[$k].Add([string]$_.IPAddress)
}
$gwMap = @{}
Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | ForEach-Object {
  $k = [uint32]$_.InterfaceIndex
  $nh = [string]$_.NextHop
  if ($nh -and $nh -ne '0.0.0.0') {
    if (-not $gwMap.ContainsKey($k)) { $gwMap[$k] = [System.Collections.Generic.List[string]]::new() }
    if (-not $gwMap[$k].Contains($nh)) { $gwMap[$k].Add($nh) }
  }
}
$dnsMap = @{}
Get-DnsClientServerAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object {
  $dnsMap[[uint32]$_.InterfaceIndex] = @($_.ServerAddresses)
}
$advMap = @{}
try {
  Get-NetAdapterAdvancedProperty -RegistryKeyword '*WakeOnMagicPacket','WakeOnMagicPacketFromS5','*WakeOnPattern','*EEE' -ErrorAction SilentlyContinue | ForEach-Object {
    $n = [string]$_.Name
    if (-not $advMap.ContainsKey($n)) { $advMap[$n] = @{} }
    $advMap[$n][[string]$_.RegistryKeyword] = [string]$_.DisplayValue
  }
} catch {}
$adapters = @(Get-NetAdapter -IncludeHidden:$false -ErrorAction SilentlyContinue | ForEach-Object {
  $a = $_
  $idx = [uint32]$a.ifIndex
  $ips = if ($ipMap.ContainsKey($idx)) { @($ipMap[$idx]) } else { @() }
  $gws = if ($gwMap.ContainsKey($idx)) { @($gwMap[$idx]) } else { @() }
  $dns = if ($dnsMap.ContainsKey($idx)) { @($dnsMap[$idx]) } else { @() }
  $regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\$($a.InterfaceGuid)"
  $staticNs = ''
  try { $staticNs = [string](Get-ItemPropertyValue -Path $regPath -Name NameServer -ErrorAction SilentlyContinue) } catch {}
  $props = if ($advMap.ContainsKey([string]$a.Name)) { $advMap[[string]$a.Name] } else { @{} }
  [pscustomobject]@{
    name = [string]$a.Name
    description = [string]$a.InterfaceDescription
    status = [string]$a.Status
    adminStatus = [string]$a.AdminStatus
    mac = [string]$a.MacAddress
    linkSpeed = [string]$a.LinkSpeed
    ifIndex = $idx
    ipv4 = $ips
    gateway = $gws
    dns = $dns
    dnsIsDhcp = [string]::IsNullOrWhiteSpace($staticNs)
    magicPacket = $props['*WakeOnMagicPacket']
    magicPacketS5 = $props['WakeOnMagicPacketFromS5']
    wakeOnPattern = $props['*WakeOnPattern']
    eee = $props['*EEE']
  }
})
$fwProfiles = @{}
Get-NetFirewallProfile -ErrorAction SilentlyContinue | ForEach-Object {
  $fwProfiles[$_.Name.ToLower()] = [bool]$_.Enabled
}
$fwRules = @(Get-NetFirewallRule -Name 'PCControl_*' -ErrorAction SilentlyContinue | ForEach-Object {
  $pf = $_ | Get-NetFirewallPortFilter -ErrorAction SilentlyContinue
  [pscustomobject]@{
    name = [string]$_.Name
    displayName = [string]$_.DisplayName
    enabled = ($_.Enabled.ToString() -eq 'True')
    protocol = if ($pf) { [string]$pf.Protocol } else { 'Any' }
    localPort = if ($pf) { (@($pf.LocalPort) -join ',') } else { 'Any' }
  }
})
$bt = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue)
$btOk = @($bt | Where-Object { $_.Status -eq 'OK' }).Count
[pscustomobject]@{
  adapters = $adapters
  fwDomain = $fwProfiles['domain']
  fwPrivate = $fwProfiles['private']
  fwPublic = $fwProfiles['public']
  fwRules = $fwRules
  btTotal = $bt.Count
  btOk = $btOk
} | ConvertTo-Json -Compress -Depth 5
"#;

    let (armed_set, ps_res, ports, (hpath, raw_hosts, groups), (rdp_enabled, rdp_port)) =
        std::thread::scope(|s| {
            let h_wol = s.spawn(|| power::query_wake_device_lists().1);
            let h_ports = s.spawn(|| {
                if include_ports {
                    query_listening_ports()
                } else {
                    vec![]
                }
            });
            let h_ps = s.spawn(|| run_powershell_utf8(script));
            let hp = hosts_file_path();
            let raw = std::fs::read_to_string(&hp).unwrap_or_default();
            let grp = parse_hosts_groups(&raw);
            let rdp = read_rdp_info();
            (
                h_wol.join().unwrap_or_default(),
                h_ps.join().unwrap_or_else(|_| Err(AppError::System("读取网络信息线程异常".into()))),
                h_ports.join().unwrap_or_default(),
                (hp, raw, grp),
                rdp,
            )
        });
    let out = ps_res?;
    let root: Value = if out.code == 0 && !out.stdout.trim().is_empty() {
        serde_json::from_str(out.stdout.trim()).unwrap_or(json!({}))
    } else {
        json!({})
    };

    let mut adapters = Vec::new();
    if let Some(arr) = root["adapters"].as_array() {
        for v in arr {
            let name = v["name"].as_str().unwrap_or("").to_string();
            let desc = v["description"].as_str().unwrap_or("").to_string();
            let status = v["status"].as_str().unwrap_or("Unknown").to_string();
            let admin = v["adminStatus"].as_str().unwrap_or("Up");
            let enabled = !status.eq_ignore_ascii_case("disabled")
                && !admin.eq_ignore_ascii_case("down");
            let wake_armed = armed_set.iter().any(|d| d.eq_ignore_ascii_case(&desc));
            adapters.push(NetAdapterInfo {
                friendly_type: classify_adapter_type(&name, &desc),
                name,
                description: desc,
                status,
                enabled,
                mac_address: v["mac"].as_str().unwrap_or("").to_string(),
                link_speed: v["linkSpeed"].as_str().unwrap_or("").to_string(),
                if_index: v["ifIndex"].as_u64().unwrap_or(0) as u32,
                ipv4: json_str_vec(&v["ipv4"]),
                gateway: json_str_vec(&v["gateway"]),
                dns_servers: json_str_vec(&v["dns"]),
                dns_is_dhcp: v["dnsIsDhcp"].as_bool().unwrap_or(true),
                wake_armed,
                magic_packet: v["magicPacket"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
                magic_packet_s5: v["magicPacketS5"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
                wake_on_pattern: v["wakeOnPattern"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
                eee: v["eee"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
            });
        }
    }
    adapters.sort_by(|a, b| {
        let up_a = if a.status.eq_ignore_ascii_case("up") { 0 } else { 1 };
        let up_b = if b.status.eq_ignore_ascii_case("up") { 0 } else { 1 };
        let t_ord = |t: &str| match t {
            "有线网卡" => 0,
            "无线网卡" => 1,
            "虚拟网卡" => 2,
            _ => 3,
        };
        up_a.cmp(&up_b)
            .then(t_ord(&a.friendly_type).cmp(&t_ord(&b.friendly_type)))
            .then(a.name.cmp(&b.name))
    });

    let managed_rules: Vec<FirewallRuleInfo> = root["fwRules"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|r| FirewallRuleInfo {
                    name: r["name"].as_str().unwrap_or("").to_string(),
                    display_name: r["displayName"].as_str().unwrap_or("").to_string(),
                    enabled: r["enabled"].as_bool().unwrap_or(true),
                    protocol: r["protocol"].as_str().unwrap_or("TCP").to_string(),
                    local_port: r["localPort"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let bt_total = root["btTotal"].as_u64().unwrap_or(0) as usize;
    let bt_ok = root["btOk"].as_u64().unwrap_or(0) as usize;
    let bluetooth_status = if bt_total == 0 {
        "未检测到蓝牙适配器".into()
    } else if bt_ok > 0 {
        format!("已就绪（{bt_ok} 个活跃蓝牙节点）")
    } else {
        "蓝牙已关闭或未连接".into()
    };

    Ok(NetworkSnapshot {
        adapters,
        proxy: read_system_proxy(),
        hosts: HostsInfo {
            path: hpath.display().to_string(),
            raw_content: raw_hosts,
            groups,
        },
        ports,
        rdp_enabled,
        rdp_port,
        firewall: FirewallSummary {
            domain_enabled: root["fwDomain"].as_bool(),
            private_enabled: root["fwPrivate"].as_bool(),
            public_enabled: root["fwPublic"].as_bool(),
            managed_rules,
        },
        bluetooth_status,
        bluetooth_devices: bt_ok,
        wol_targets: load_wol_targets(store),
    })
}

fn json_str_vec(v: &Value) -> Vec<String> {
    match v {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        _ => vec![],
    }
}

fn validate_adapter_name(name: &str) -> AppResult<String> {
    let clean = name.trim();
    if clean.is_empty() || clean.len() > 128 || clean.chars().any(char::is_control) {
        return Err(AppError::InvalidInput("网卡名称不合法".into()));
    }
    Ok(clean.to_string())
}

// ==================== Direct Elevated Implementations ====================

pub fn net_adapter_toggle_direct(name: &str, enabled: bool) -> AppResult<Value> {
    let clean = validate_adapter_name(name)?;
    let q = ps_quote(&clean)?;
    let cmd = if enabled {
        format!("Enable-NetAdapter -Name {q} -Confirm:$false")
    } else {
        format!("Disable-NetAdapter -Name {q} -Confirm:$false")
    };
    let out = run_powershell_utf8(&cmd)?;
    if out.code != 0 {
        return Err(AppError::System(format!(
            "{}网卡「{clean}」失败: {}",
            if enabled { "启用" } else { "禁用" },
            out.stderr.trim()
        )));
    }
    Ok(json!({ "name": clean, "enabled": enabled }))
}

pub fn net_dns_set_direct(interface_alias: &str, mode: &str, servers: &[String]) -> AppResult<Value> {
    let clean = validate_adapter_name(interface_alias)?;
    let q = ps_quote(&clean)?;
    let script = match mode {
        "dhcp" => format!("Set-DnsClientServerAddress -InterfaceAlias {q} -ResetServerAddresses"),
        "static" => {
            if servers.is_empty() || servers.len() > 4 {
                return Err(AppError::InvalidInput("请提供 1 到 4 个 IPv4 DNS 地址".into()));
            }
            let mut validated = Vec::with_capacity(servers.len());
            for s in servers {
                let ip: Ipv4Addr = s
                    .trim()
                    .parse()
                    .map_err(|_| AppError::InvalidInput(format!("非法 IPv4 DNS 地址: {s}")))?;
                validated.push(format!("'{ip}'"));
            }
            format!(
                "Set-DnsClientServerAddress -InterfaceAlias {q} -ServerAddresses @({})",
                validated.join(",")
            )
        }
        _ => return Err(AppError::InvalidInput(format!("不支持的 DNS 模式: {mode}"))),
    };
    let out = run_powershell_utf8(&script)?;
    if out.code != 0 {
        return Err(AppError::System(format!(
            "修改网卡「{clean}」DNS 失败: {}",
            out.stderr.trim()
        )));
    }
    let _ = run_hidden_oem("ipconfig.exe", &["/flushdns"]);
    Ok(json!({ "interfaceAlias": clean, "mode": mode, "servers": servers }))
}

pub fn net_hosts_write_direct(content: &str) -> AppResult<Value> {
    if content.len() > MAX_HOSTS_BYTES {
        return Err(AppError::InvalidInput("hosts 文件超过 1 MiB 大小限制".into()));
    }
    let p = hosts_file_path();
    crate::core::win_util::atomic_write_str(&p, content)?;
    let _ = run_hidden_oem("ipconfig.exe", &["/flushdns"]);
    Ok(json!({ "bytes": content.len(), "path": p.display().to_string() }))
}

pub fn kill_process_direct(pid: u32) -> AppResult<Value> {
    if pid <= 4 || pid == std::process::id() {
        return Err(AppError::InvalidInput("禁止结束关键系统进程或本程序自身".into()));
    }
    if let Some(p) = crate::core::win_util::list_processes_basic(false)
        .into_iter()
        .find(|x| x.pid == pid)
    {
        let nm = p.name.to_lowercase();
        if PROTECTED_PROCS.iter().any(|&x| x == nm) {
            return Err(AppError::InvalidInput(format!(
                "进程 {nm} (PID {pid}) 为受保护的系统核心进程，禁止结束"
            )));
        }
    }
    let pid_str = pid.to_string();
    let out = run_hidden_oem("taskkill.exe", &["/PID", &pid_str, "/F"])?;
    if out.code != 0 {
        return Err(AppError::System(format!(
            "结束进程 PID {pid} 失败: {} {}",
            out.stdout.trim(),
            out.stderr.trim()
        )));
    }
    Ok(json!({ "pid": pid, "killed": true }))
}

pub fn set_rdp_enabled_direct(enabled: bool) -> AppResult<Value> {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        reg::write_dword(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\Terminal Server",
            "fDenyTSConnections",
            if enabled { 0 } else { 1 },
            false,
        )?;
        let fw_cmd = if enabled {
            "Enable-NetFirewallRule -DisplayGroup 'Remote Desktop' -ErrorAction SilentlyContinue; \
             Enable-NetFirewallRule -DisplayGroup '远程桌面' -ErrorAction SilentlyContinue"
        } else {
            "Disable-NetFirewallRule -DisplayGroup 'Remote Desktop' -ErrorAction SilentlyContinue; \
             Disable-NetFirewallRule -DisplayGroup '远程桌面' -ErrorAction SilentlyContinue"
        };
        let _ = run_powershell_utf8(fw_cmd);
        Ok(json!({ "rdpEnabled": enabled }))
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err(AppError::System("仅支持 Windows".into()))
    }
}

pub fn firewall_quick_rule_direct(
    name: &str,
    port: u16,
    protocol: &str,
    action: &str,
) -> AppResult<Value> {
    let clean_name = name.trim();
    if !clean_name.starts_with("PCControl_")
        || clean_name.len() > 80
        || !clean_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(AppError::InvalidInput(
            "防火墙规则名必须以 PCControl_ 开头且仅含字母数字/下划线/短横线".into(),
        ));
    }
    let q_name = ps_quote(clean_name)?;
    match action {
        "allow" => {
            if port == 0 {
                return Err(AppError::InvalidInput("端口号必须在 1–65535 之间".into()));
            }
            let proto = match protocol.to_uppercase().as_str() {
                "TCP" => "TCP",
                "UDP" => "UDP",
                _ => return Err(AppError::InvalidInput("协议仅支持 TCP 或 UDP".into())),
            };
            let disp = format!("PC Control 放行 {proto} {port} ({clean_name})");
            let q_disp = ps_quote(&disp)?;
            let ps = format!(
                "Remove-NetFirewallRule -Name {q_name} -ErrorAction SilentlyContinue; \
                 New-NetFirewallRule -Name {q_name} -DisplayName {q_disp} -Direction Inbound -Action Allow -Protocol {proto} -LocalPort {port} | Out-Null"
            );
            let out = run_powershell_utf8(&ps)?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "添加防火墙规则失败: {}",
                    out.stderr.trim()
                )));
            }
            Ok(json!({ "name": clean_name, "port": port, "protocol": proto, "action": "allow" }))
        }
        "remove" => {
            let ps = format!("Remove-NetFirewallRule -Name {q_name} -ErrorAction SilentlyContinue");
            let out = run_powershell_utf8(&ps)?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "移除防火墙规则失败: {}",
                    out.stderr.trim()
                )));
            }
            Ok(json!({ "name": clean_name, "action": "remove" }))
        }
        _ => Err(AppError::InvalidInput(format!("不支持的防火墙操作: {action}"))),
    }
}

pub fn set_nic_wol_property_direct(
    interface_alias: &str,
    keyword: &str,
    value: &str,
) -> AppResult<Value> {
    let clean = validate_adapter_name(interface_alias)?;
    if !ALLOWED_WOL_KEYWORDS.contains(&keyword) {
        return Err(AppError::InvalidInput(format!(
            "不允许修改的网卡高级属性: {keyword}"
        )));
    }
    if value != "0" && value != "1" {
        return Err(AppError::InvalidInput("属性值仅允许 0（关闭）或 1（开启）".into()));
    }
    let q_name = ps_quote(&clean)?;
    let q_kw = ps_quote(keyword)?;
    let ps = format!(
        "Set-NetAdapterAdvancedProperty -Name {q_name} -RegistryKeyword {q_kw} -RegistryValue '{value}'"
    );
    let out = run_powershell_utf8(&ps)?;
    if out.code != 0 {
        return Err(AppError::System(format!(
            "修改网卡属性 {keyword} 失败: {}",
            out.stderr.trim()
        )));
    }
    Ok(json!({ "interfaceAlias": clean, "keyword": keyword, "value": value }))
}

// ==================== Action Handlers ====================

pub struct NetAdapterToggleAction;
impl ActionHandler for NetAdapterToggleAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.adapter.toggle".into(),
            module: "network".into(),
            title: "启用 / 禁用网络适配器".into(),
            description: "开关指定有线、无线或虚拟网卡（支持一键回滚）".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let name = validate_adapter_name(input["name"].as_str().unwrap_or(""))?;
        let enabled = input["enabled"]
            .as_bool()
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let prev = input["currentEnabled"].as_bool().unwrap_or(!enabled);
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{}网卡「{name}」", if enabled { "启用" } else { "禁用" }),
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: prev != enabled,
            before: json!({ "name": name, "enabled": prev }),
            after: json!({ "name": name, "enabled": enabled }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let name = validate_adapter_name(input["name"].as_str().unwrap_or(""))?;
        let enabled = input["enabled"].as_bool().unwrap_or(true);
        ctx.elevated.execute(ElevatedCommand::NetAdapterToggle {
            name: name.clone(),
            enabled,
        })?;
        Ok((
            format!("已{}网卡「{name}」", if enabled { "启用" } else { "禁用" }),
            json!({ "name": name, "enabled": enabled }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let name = validate_adapter_name(snap["name"].as_str().unwrap_or(""))?;
        let prev = snap["enabled"].as_bool().unwrap_or(true);
        ctx.elevated.execute(ElevatedCommand::NetAdapterToggle {
            name: name.clone(),
            enabled: prev,
        })?;
        Ok((
            format!("已恢复网卡「{name}」为{}", if prev { "启用" } else { "禁用" }),
            json!({ "name": name, "enabled": prev }),
            true,
        ))
    }
}

pub struct NetDnsSetAction;
impl ActionHandler for NetDnsSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.dns.set".into(),
            module: "network".into(),
            title: "切换网卡 DNS 服务器".into(),
            description: "将网卡 IPv4 DNS 切换为自动 (DHCP) 或指定预设/自定义 DNS".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let alias = validate_adapter_name(input["interfaceAlias"].as_str().unwrap_or(""))?;
        let mode = input["mode"].as_str().unwrap_or("dhcp").to_string();
        let servers: Vec<String> = input["servers"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if mode == "static" {
            if servers.is_empty() {
                return Err(AppError::InvalidInput("静态 DNS 至少需要一个 IPv4 地址".into()));
            }
            for s in &servers {
                let _: Ipv4Addr = s
                    .parse()
                    .map_err(|_| AppError::InvalidInput(format!("非法 IPv4 地址: {s}")))?;
            }
        }
        let prev_is_dhcp = input["prevIsDhcp"].as_bool().unwrap_or(true);
        let prev_servers = json_str_vec(&input["prevServers"]);
        let prev_mode = if prev_is_dhcp { "dhcp" } else { "static" };
        let changed = prev_mode != mode || (mode == "static" && prev_servers != servers);
        let label = if mode == "dhcp" {
            "自动获取 (DHCP)".into()
        } else {
            servers.join(", ")
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("网卡「{alias}」DNS 设为 {label}"),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            changed,
            before: json!({ "interfaceAlias": alias, "mode": prev_mode, "servers": prev_servers }),
            after: json!({ "interfaceAlias": alias, "mode": mode, "servers": servers }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let alias = validate_adapter_name(input["interfaceAlias"].as_str().unwrap_or(""))?;
        let mode = input["mode"].as_str().unwrap_or("dhcp").to_string();
        let servers = json_str_vec(&input["servers"]);
        ctx.elevated.execute(ElevatedCommand::NetDnsSet {
            interface_alias: alias.clone(),
            mode: mode.clone(),
            servers: servers.clone(),
        })?;
        let desc = if mode == "dhcp" {
            "自动获取 (DHCP)".into()
        } else {
            servers.join(" / ")
        };
        Ok((
            format!("已将「{alias}」DNS 切换为 {desc} 并刷新缓存"),
            json!({ "interfaceAlias": alias, "mode": mode, "servers": servers }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let alias = validate_adapter_name(snap["interfaceAlias"].as_str().unwrap_or(""))?;
        let mode = snap["mode"].as_str().unwrap_or("dhcp").to_string();
        let servers = json_str_vec(&snap["servers"]);
        let eff_mode = if mode == "static" && servers.is_empty() {
            "dhcp".to_string()
        } else {
            mode
        };
        ctx.elevated.execute(ElevatedCommand::NetDnsSet {
            interface_alias: alias.clone(),
            mode: eff_mode.clone(),
            servers: servers.clone(),
        })?;
        Ok((
            format!("已还原网卡「{alias}」的 DNS 设置"),
            json!({ "interfaceAlias": alias, "mode": eff_mode, "servers": servers }),
            true,
        ))
    }
}

pub struct NetDnsFlushAction;
impl ActionHandler for NetDnsFlushAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.dns.flush".into(),
            module: "network".into(),
            title: "刷新 DNS 解析缓存".into(),
            description: "清空 Windows 本地 DNS 缓存，解决网页打不开或域名解析过期".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: false,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, _input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: "执行 ipconfig /flushdns 清空本地 DNS 缓存".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed: true,
            before: json!({}),
            after: json!({ "flushed": true }),
        })
    }
    fn apply(&self, _input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let out = run_hidden_oem("ipconfig.exe", &["/flushdns"])?;
        if out.code != 0 {
            return Err(AppError::System(format!("刷新 DNS 缓存失败: {}", out.stderr.trim())));
        }
        Ok(("已清空本机 DNS 解析缓存".into(), json!({ "flushed": true }), false))
    }
}

pub struct NetProxySetAction;
impl ActionHandler for NetProxySetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.proxy.set".into(),
            module: "network".into(),
            title: "设置系统代理".into(),
            description: "开关当前用户的 Windows HTTP/HTTPS 系统代理及地址（免管理员）".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_system_proxy())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let cur = read_system_proxy();
        let enabled = input["enabled"].as_bool().unwrap_or(cur.enabled);
        let server = input["server"]
            .as_str()
            .unwrap_or(&cur.server)
            .trim()
            .to_string();
        let override_list = input["overrideList"]
            .as_str()
            .unwrap_or(&cur.override_list)
            .trim()
            .to_string();
        if enabled && server.is_empty() {
            return Err(AppError::InvalidInput("开启系统代理前请填写代理地址（如 127.0.0.1:7890）".into()));
        }
        let next = SystemProxyInfo {
            enabled,
            server,
            override_list,
        };
        let changed = cur.enabled != next.enabled
            || cur.server != next.server
            || cur.override_list != next.override_list;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: if next.enabled {
                format!("开启系统代理：{}", next.server)
            } else {
                "关闭系统代理".into()
            },
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed,
            before: serde_json::to_value(&cur)?,
            after: serde_json::to_value(&next)?,
        })
    }
    fn apply(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let cur = read_system_proxy();
        let enabled = input["enabled"].as_bool().unwrap_or(cur.enabled);
        let server = input["server"].as_str().unwrap_or(&cur.server).trim().to_string();
        let override_list = input["overrideList"]
            .as_str()
            .unwrap_or(&cur.override_list)
            .trim()
            .to_string();
        write_system_proxy(enabled, &server, &override_list)?;
        let msg = if enabled {
            format!("已开启系统代理（{server}）")
        } else {
            "已关闭系统代理".into()
        };
        Ok((
            msg,
            serde_json::to_value(SystemProxyInfo {
                enabled,
                server,
                override_list,
            })?,
            false,
        ))
    }
    fn rollback(&self, snap: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let prev: SystemProxyInfo = serde_json::from_value(snap.clone())?;
        write_system_proxy(prev.enabled, &prev.server, &prev.override_list)?;
        Ok(("已还原系统代理设置".into(), snap.clone(), false))
    }
}

fn write_system_proxy(enabled: bool, server: &str, override_list: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let sub = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        reg::write_dword(RegHive::Hkcu, sub, "ProxyEnable", if enabled { 1 } else { 0 }, false)?;
        reg::write_string(RegHive::Hkcu, sub, "ProxyServer", server, false, false)?;
        if !override_list.is_empty() {
            reg::write_string(RegHive::Hkcu, sub, "ProxyOverride", override_list, false, false)?;
        }
        crate::core::win_util::broadcast_setting_change("Internet Settings");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (enabled, server, override_list);
        Err(AppError::System("仅支持 Windows".into()))
    }
}

pub struct NetHostsSaveAction;
impl ActionHandler for NetHostsSaveAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.hosts.save".into(),
            module: "network".into(),
            title: "保存 Hosts 文件".into(),
            description: "备份原 hosts 内容后写入新规则并刷新 DNS 缓存（支持一键回滚）".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        let content = std::fs::read_to_string(hosts_file_path()).unwrap_or_default();
        Ok(json!({ "content": content }))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let before = std::fs::read_to_string(hosts_file_path()).unwrap_or_default();
        let next = if let Some(raw) = input["rawContent"].as_str() {
            raw.to_string()
        } else if let Ok(groups) = serde_json::from_value::<Vec<HostsGroup>>(input["groups"].clone()) {
            render_hosts_groups(&groups)
        } else {
            return Err(AppError::InvalidInput("缺少 rawContent 或 groups".into()));
        };
        if next.len() > MAX_HOSTS_BYTES {
            return Err(AppError::InvalidInput("hosts 内容超过 1 MiB 限制".into()));
        }
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("更新 hosts 文件（{} → {} 字节）", before.len(), next.len()),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            changed: before != next,
            before: json!({ "content": before }),
            after: json!({ "content": next }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let next = if let Some(raw) = input["rawContent"].as_str() {
            raw.to_string()
        } else {
            let groups: Vec<HostsGroup> = serde_json::from_value(input["groups"].clone())?;
            render_hosts_groups(&groups)
        };
        ctx.elevated.execute(ElevatedCommand::NetHostsWrite {
            content: next.clone(),
        })?;
        Ok((
            "已保存 hosts 文件并自动刷新 DNS（旧版本已存入快照）".into(),
            json!({ "bytes": next.len() }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let prev = snap["content"]
            .as_str()
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少原 hosts 内容".into()))?
            .to_string();
        ctx.elevated.execute(ElevatedCommand::NetHostsWrite {
            content: prev.clone(),
        })?;
        Ok((
            "已将 hosts 文件还原为修改前备份".into(),
            json!({ "bytes": prev.len() }),
            true,
        ))
    }
}

pub struct NetPortKillAction;
impl ActionHandler for NetPortKillAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.port.kill".into(),
            module: "network".into(),
            title: "结束占用端口的进程".into(),
            description: "强制终止指定非受保护进程 PID 以释放本地端口".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: false,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let pid = input["pid"]
            .as_u64()
            .ok_or_else(|| AppError::InvalidInput("缺少 pid".into()))? as u32;
        if pid <= 4 || pid == std::process::id() {
            return Err(AppError::InvalidInput("禁止结束关键系统进程或本程序自身".into()));
        }
        let pname = input["processName"].as_str().unwrap_or("");
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("结束进程 {pname} (PID {pid})"),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            changed: true,
            before: json!({ "pid": pid, "processName": pname }),
            after: json!({ "pid": pid, "killed": true }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let pid = input["pid"].as_u64().unwrap_or(0) as u32;
        let pname = input["processName"].as_str().unwrap_or("进程");
        ctx.elevated.execute(ElevatedCommand::KillProcess { pid })?;
        Ok((
            format!("已结束进程「{pname}」(PID {pid})"),
            json!({ "pid": pid, "killed": true }),
            true,
        ))
    }
}

pub struct NetRdpSetAction;
impl ActionHandler for NetRdpSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.rdp.set".into(),
            module: "network".into(),
            title: "开关 Windows 远程桌面 (RDP)".into(),
            description: "修改 fDenyTSConnections 并同步放行/关闭系统自带远程桌面防火墙规则".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        let (en, port) = read_rdp_info();
        Ok(json!({ "enabled": en, "port": port }))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let (cur, port) = read_rdp_info();
        let enabled = input["enabled"]
            .as_bool()
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{} Windows 远程桌面 (端口 {port})", if enabled { "开启" } else { "关闭" }),
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: cur != enabled,
            before: json!({ "enabled": cur, "port": port }),
            after: json!({ "enabled": enabled, "port": port }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let enabled = input["enabled"].as_bool().unwrap_or(false);
        ctx.elevated.execute(ElevatedCommand::SetRdpEnabled { enabled })?;
        Ok((
            format!("已{} Windows 远程桌面 (RDP)", if enabled { "开启" } else { "关闭" }),
            json!({ "enabled": enabled }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let prev = snap["enabled"].as_bool().unwrap_or(false);
        ctx.elevated.execute(ElevatedCommand::SetRdpEnabled { enabled: prev })?;
        Ok((
            format!("已将远程桌面恢复为{}", if prev { "开启" } else { "关闭" }),
            json!({ "enabled": prev }),
            true,
        ))
    }
}

pub struct NetFirewallRuleAction;
impl ActionHandler for NetFirewallRuleAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.firewall.rule".into(),
            module: "network".into(),
            title: "防火墙快捷放行端口".into(),
            description: "添加或移除由 PC Control 托管的入站端口放行规则".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let action = input["action"].as_str().unwrap_or("allow").to_string();
        let port = input["port"].as_u64().unwrap_or(0) as u16;
        let proto = input["protocol"].as_str().unwrap_or("TCP").to_uppercase();
        let raw_name = input["name"].as_str().unwrap_or("").trim();
        let name = if raw_name.is_empty() {
            format!("PCControl_{proto}_{port}")
        } else if raw_name.starts_with("PCControl_") {
            raw_name.to_string()
        } else {
            let safe: String = raw_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
                .collect();
            format!("PCControl_{safe}")
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: if action == "allow" {
                format!("防火墙放行入站 {proto} 端口 {port}")
            } else {
                format!("移除防火墙规则 {name}")
            },
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: true,
            before: json!({ "name": name, "port": port, "protocol": proto, "existed": action == "remove" }),
            after: json!({ "name": name, "port": port, "protocol": proto, "action": action }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let prev = self.preview(input, ctx)?;
        let name = prev.after["name"].as_str().unwrap_or("").to_string();
        let port = prev.after["port"].as_u64().unwrap_or(0) as u16;
        let proto = prev.after["protocol"].as_str().unwrap_or("TCP").to_string();
        let action = prev.after["action"].as_str().unwrap_or("allow").to_string();
        ctx.elevated.execute(ElevatedCommand::FirewallQuickRule {
            name: name.clone(),
            port,
            protocol: proto.clone(),
            action: action.clone(),
        })?;
        let msg = if action == "allow" {
            format!("已放行入站 {proto} 端口 {port}")
        } else {
            format!("已移除防火墙规则「{name}」")
        };
        Ok((msg, prev.after, true))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let name = snap["name"].as_str().unwrap_or("").to_string();
        let port = snap["port"].as_u64().unwrap_or(0) as u16;
        let proto = snap["protocol"].as_str().unwrap_or("TCP").to_string();
        let existed = snap["existed"].as_bool().unwrap_or(false);
        let op = if existed { "allow" } else { "remove" };
        ctx.elevated.execute(ElevatedCommand::FirewallQuickRule {
            name: name.clone(),
            port,
            protocol: proto,
            action: op.into(),
        })?;
        Ok((
            format!("已回滚防火墙规则「{name}」"),
            json!({ "name": name, "restored": op }),
            true,
        ))
    }
}

pub struct NetWolNicPropAction;
impl ActionHandler for NetWolNicPropAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.wol.nic_prop".into(),
            module: "network".into(),
            title: "调整网卡 WOL / 节能属性".into(),
            description: "开关网卡的魔术封包唤醒、S5 关机唤醒、模式匹配或节能以太网 (EEE)".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let alias = validate_adapter_name(input["interfaceAlias"].as_str().unwrap_or(""))?;
        let keyword = input["keyword"].as_str().unwrap_or("").to_string();
        if !ALLOWED_WOL_KEYWORDS.contains(&keyword.as_str()) {
            return Err(AppError::InvalidInput("不支持的网卡属性".into()));
        }
        let enabled = input["enabled"].as_bool().unwrap_or(true);
        let val = if enabled { "1" } else { "0" };
        let prev_val = if enabled { "0" } else { "1" };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("网卡「{alias}」{keyword} → {}", if enabled { "开启" } else { "关闭" }),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            changed: true,
            before: json!({ "interfaceAlias": alias, "keyword": keyword, "value": prev_val }),
            after: json!({ "interfaceAlias": alias, "keyword": keyword, "value": val }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let alias = validate_adapter_name(input["interfaceAlias"].as_str().unwrap_or(""))?;
        let keyword = input["keyword"].as_str().unwrap_or("").to_string();
        let enabled = input["enabled"].as_bool().unwrap_or(true);
        let value = if enabled { "1" } else { "0" }.to_string();
        ctx.elevated.execute(ElevatedCommand::SetNicWolProperty {
            interface_alias: alias.clone(),
            keyword: keyword.clone(),
            value: value.clone(),
        })?;
        Ok((
            format!("已将「{alias}」的 {keyword} 设为{}", if enabled { "开启" } else { "关闭" }),
            json!({ "interfaceAlias": alias, "keyword": keyword, "value": value }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let alias = validate_adapter_name(snap["interfaceAlias"].as_str().unwrap_or(""))?;
        let keyword = snap["keyword"].as_str().unwrap_or("").to_string();
        let value = snap["value"].as_str().unwrap_or("1").to_string();
        ctx.elevated.execute(ElevatedCommand::SetNicWolProperty {
            interface_alias: alias.clone(),
            keyword: keyword.clone(),
            value: value.clone(),
        })?;
        Ok((
            format!("已还原网卡「{alias}」的 {keyword}"),
            snap.clone(),
            true,
        ))
    }
}

pub struct NetWolSendAction;
impl ActionHandler for NetWolSendAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.wol.send".into(),
            module: "network".into(),
            title: "发送局域网 WOL 唤醒包".into(),
            description: "向局域网内指定 MAC 地址的设备广播魔术封包以远程开机".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: false,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let mac_bytes = parse_mac_bytes(input["mac"].as_str().unwrap_or(""))?;
        let formatted = format_mac(&mac_bytes);
        let broadcast = input["broadcast"].as_str().unwrap_or("255.255.255.255").trim();
        let port = input["port"].as_u64().unwrap_or(9) as u16;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("向 {formatted} 发送 WOL 魔术包 ({broadcast}:{port})"),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed: true,
            before: json!({}),
            after: json!({ "mac": formatted, "broadcast": broadcast, "port": port }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let mac = input["mac"].as_str().unwrap_or("");
        let broadcast = input["broadcast"].as_str().unwrap_or("255.255.255.255").trim();
        let port = input["port"].as_u64().unwrap_or(9) as u16;
        let formatted = send_wol_magic_packet(mac, broadcast, port)?;
        if input["save"].as_bool().unwrap_or(false) {
            let label = input["name"].as_str().unwrap_or("局域网设备").trim();
            let mut list = load_wol_targets(ctx.store);
            if let Some(existing) = list.iter_mut().find(|t| t.mac.eq_ignore_ascii_case(&formatted)) {
                existing.name = if label.is_empty() { existing.name.clone() } else { label.into() };
                existing.broadcast = if broadcast.is_empty() { "255.255.255.255".into() } else { broadcast.into() };
                existing.port = if port == 0 { 9 } else { port };
            } else {
                list.push(WolTarget {
                    id: Uuid::new_v4().to_string(),
                    name: if label.is_empty() { formatted.clone() } else { label.into() },
                    mac: formatted.clone(),
                    broadcast: if broadcast.is_empty() { "255.255.255.255".into() } else { broadcast.into() },
                    port: if port == 0 { 9 } else { port },
                });
            }
            let _ = save_wol_targets(ctx.store, &list);
        }
        Ok((
            format!("已向 {formatted} 发送远程开机唤醒包"),
            json!({ "mac": formatted, "broadcast": broadcast, "port": port }),
            false,
        ))
    }
}

pub struct NetWolTargetDeleteAction;
impl ActionHandler for NetWolTargetDeleteAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "network.wol.target_delete".into(),
            module: "network".into(),
            title: "删除已保存的 WOL 设备".into(),
            description: "从常用远程开机列表中移除一条记录".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }
    fn read_state(&self, ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(load_wol_targets(ctx.store))?)
    }
    fn preview(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let id = input["id"].as_str().unwrap_or("");
        let list = load_wol_targets(ctx.store);
        let changed = list.iter().any(|t| t.id == id);
        let after: Vec<WolTarget> = list.iter().filter(|t| t.id != id).cloned().collect();
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("删除常用唤醒设备 {id}"),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed,
            before: json!({ "targets": list }),
            after: json!({ "targets": after }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let id = input["id"].as_str().unwrap_or("");
        let mut list = load_wol_targets(ctx.store);
        list.retain(|t| t.id != id);
        save_wol_targets(ctx.store, &list)?;
        Ok(("已移除常用远程开机设备".into(), json!({ "count": list.len() }), false))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let list: Vec<WolTarget> = serde_json::from_value(snap["targets"].clone())?;
        save_wol_targets(ctx.store, &list)?;
        Ok(("已恢复常用远程开机设备".into(), json!({ "count": list.len() }), false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wol_magic_packet_format() {
        let mac = parse_mac_bytes("00-11-22-33-44-55").unwrap();
        assert_eq!(format_mac(&mac), "00-11-22-33-44-55");
        assert_eq!(parse_mac_bytes("00:11:22:33:44:55").unwrap(), mac);
        assert!(parse_mac_bytes("invalid").is_err());

        let pkt = build_wol_magic_packet(mac);
        assert_eq!(pkt.len(), 102);
        assert_eq!(&pkt[..6], &[0xFF; 6]);
        assert_eq!(&pkt[6..12], &mac);
        assert_eq!(&pkt[96..102], &mac);
    }

    #[test]
    fn hosts_group_parse_and_render() {
        let raw = "\
# comment
127.0.0.1 localhost
# === [PCControl:开发测试] ===
127.0.0.1 api.local # local api
# 10.0.0.5 db.local
";
        let groups = parse_hosts_groups(raw);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "默认规则");
        assert_eq!(groups[0].rules.len(), 1);
        assert_eq!(groups[1].name, "开发测试");
        assert_eq!(groups[1].rules.len(), 2);
        assert!(groups[1].rules[0].enabled);
        assert!(!groups[1].rules[1].enabled);

        let rendered = render_hosts_groups(&groups);
        let reparsed = parse_hosts_groups(&rendered);
        assert_eq!(reparsed.len(), 2);
        assert_eq!(reparsed[1].rules[0].host, "api.local");
    }
}
