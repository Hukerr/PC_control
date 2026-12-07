use chrono::Local;
use serde_json::Value;
use uuid::Uuid;

use crate::core::error::{AppError, AppResult};
use crate::core::store::Store;
use crate::core::types::{ActiveNetRouteInfo, RegHive, SpeedTestNode, SpeedTestResult};
use crate::core::win_util;

const SPEEDTEST_HISTORY_KV: &str = "speedtest_history";
const MAX_HISTORY_ITEMS: usize = 10;

pub fn list_speedtest_nodes() -> Vec<SpeedTestNode> {
    vec![
        SpeedTestNode {
            id: "auto".into(),
            label: "自动选推荐节点（推荐）".into(),
            region: "智能探测".into(),
            desc: "优先探测腾讯云/中科大/华为云/清华等不限速国内高速服务器（避开易限速节点）。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "tencent".into(),
            label: "腾讯云软件源镜像（推荐）".into(),
            region: "中国大陆".into(),
            desc: "腾讯云国内 CDN，对家宽限速少，实测可跑满 500M–千兆宽带。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "ustc".into(),
            label: "中科大开源镜像站".into(),
            region: "中国大陆".into(),
            desc: "教育网与三大运营商多线高带宽服务器，常年稳定不限速。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "huawei".into(),
            label: "华为云开源镜像站".into(),
            region: "中国大陆".into(),
            desc: "华为云国内高速分发节点，备用国内大带宽线路。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "tuna".into(),
            label: "清华大学 TUNA 镜像".into(),
            region: "中国大陆".into(),
            desc: "国内老牌高速开源镜像站，适合验证北方/教育网带宽。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "aliyun".into(),
            label: "阿里云开源镜像站（部分家宽限速）".into(),
            region: "中国大陆".into(),
            desc: "延迟很低，但部分普通家庭宽带可能被限速在 ~8 Mbps，测出偏低属正常，请换腾讯云/中科大。".into(),
            supports_upload: false,
        },
        SpeedTestNode {
            id: "cloudflare".into(),
            label: "Cloudflare 全球测速（含上传）".into(),
            region: "国际 / 代理".into(),
            desc: "同时支持下载 + 上传速率测试，用于测跨境网站或代理节点速度（非国内家宽上限）。".into(),
            supports_upload: true,
        },
    ]
}

fn friendly_wifi_standard(radio: &str) -> String {
    let lower = radio.to_ascii_lowercase();
    if lower.contains("802.11be") {
        "Wi-Fi 7 (802.11be)".into()
    } else if lower.contains("802.11ax") {
        "Wi-Fi 6 / 6E (802.11ax)".into()
    } else if lower.contains("802.11ac") {
        "Wi-Fi 5 (802.11ac)".into()
    } else if lower.contains("802.11n") {
        "Wi-Fi 4 (802.11n)".into()
    } else {
        radio.trim().to_string()
    }
}

/// Parses `netsh wlan show interfaces` (zh-CN and en-US) for active Wi-Fi SSID, signal %, and radio type.
pub fn parse_active_wifi_interface(raw: &str) -> (Option<String>, Option<u32>, Option<String>) {
    let mut ssid = None;
    let mut signal = None;
    let mut radio = None;
    let mut connected = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(':').or_else(|| trimmed.split_once('：')) else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        let key_l = key.to_ascii_lowercase();
        if key_l == "state" || key == "状态" {
            if val.contains("已连接") || val.eq_ignore_ascii_case("connected") {
                connected = true;
            }
        } else if (key_l == "ssid" || key == "SSID") && !key_l.contains("bssid") && ssid.is_none() {
            if !val.is_empty() {
                ssid = Some(val.to_string());
            }
        } else if (key_l == "signal" || key == "信号") && signal.is_none() {
            let digits: String = val.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<u32>() {
                signal = Some(n.min(100));
            }
        } else if (key_l == "radio type" || key == "无线电类型") && radio.is_none() {
            if !val.is_empty() {
                radio = Some(friendly_wifi_standard(val));
            }
        }
    }
    if connected || ssid.is_some() {
        (ssid, signal, radio)
    } else {
        (None, None, None)
    }
}

fn read_system_proxy() -> (bool, String) {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let key = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        let on = reg::read_dword(RegHive::Hkcu, key, "ProxyEnable", false).unwrap_or(0) != 0;
        let srv = reg::read_string(RegHive::Hkcu, key, "ProxyServer", false)
            .map(|(s, _)| s)
            .unwrap_or_default();
        (on, srv)
    }
    #[cfg(not(windows))]
    {
        (false, String::new())
    }
}

fn classify_adapter_kind(name: &str, desc: &str, phys_media: &str, is_virtual: bool) -> &'static str {
    let combo = format!("{} {} {}", name, desc, phys_media).to_ascii_lowercase();
    let looks_vpn = combo.contains("wintun")
        || combo.contains("wireguard")
        || combo.contains("tun ")
        || combo.contains("tap-windows")
        || combo.contains("mihomo")
        || combo.contains("clash")
        || combo.contains("sing-box")
        || combo.contains("sing-tun")
        || combo.contains("singbox")
        || combo.contains("tailscale")
        || combo.contains("zerotier")
        || combo.contains("openvpn")
        || combo.contains("vpn")
        || combo.contains("warp")
        || combo.contains("nekoray")
        || combo.contains("v2ray")
        || combo.contains("flclash")
        || combo.contains("metacubex");
    if looks_vpn {
        return "vpn";
    }
    let looks_wifi = combo.contains("802.11")
        || combo.contains("wi-fi")
        || combo.contains("wifi")
        || combo.contains("wireless")
        || combo.contains("wlan")
        || combo.contains("native 802.11");
    if looks_wifi {
        return "wifi";
    }
    if is_virtual
        || combo.contains("hyper-v")
        || combo.contains("vethernet")
        || combo.contains("vmware")
        || combo.contains("virtualbox")
        || combo.contains("loopback")
    {
        return "vpn";
    }
    let looks_eth = combo.contains("802.3")
        || combo.contains("ethernet")
        || combo.contains("以太网")
        || combo.contains("gigabit")
        || combo.contains("pcie gbe")
        || combo.contains("realtek gaming")
        || combo.contains("i225")
        || combo.contains("i226");
    if looks_eth {
        "ethernet"
    } else {
        "other"
    }
}

/// Purely local read-only detection of the active default-route internet interface (Ethernet vs Wi-Fi vs VPN).
pub fn detect_active_connection_info() -> AppResult<ActiveNetRouteInfo> {
    let (proxy_enabled, proxy_server) = read_system_proxy();

    let ps = r#"
$route = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -AddressFamily IPv4 -ErrorAction SilentlyContinue |
  Where-Object { $_.NextHop -ne '0.0.0.0' -or $_.InterfaceAlias -match 'tun|clash|mihomo|vpn|wireguard|sing|wintun' } |
  Sort-Object { $_.RouteMetric + $_.InterfaceMetric } |
  Select-Object -First 1
if (-not $route) {
  $route = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -AddressFamily IPv4 -ErrorAction SilentlyContinue |
    Sort-Object { $_.RouteMetric + $_.InterfaceMetric } |
    Select-Object -First 1
}

$primary = $null
$ip = ''
$gw = ''
if ($route) {
  $primary = Get-NetAdapter -InterfaceIndex $route.InterfaceIndex -ErrorAction SilentlyContinue | Select-Object -First 1
  $gw = [string]$route.NextHop
  $ipObj = Get-NetIPAddress -InterfaceIndex $route.InterfaceIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue |
    Where-Object { $_.IPAddress -notlike '169.254.*' } | Select-Object -First 1
  if ($ipObj) { $ip = [string]$ipObj.IPAddress }
}

$phys = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' } | ForEach-Object {
  $ifMetric = (Get-NetIPInterface -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1).InterfaceMetric
  $pip = (Get-NetIPAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '169.254.*' } | Select-Object -First 1).IPAddress
  [pscustomobject]@{
    name = [string]$_.Name
    desc = [string]$_.InterfaceDescription
    pmedia = [string]$_.PhysicalMediaType
    link = [string]$_.LinkSpeed
    speedBps = [uint64]($(if ($_.Speed) { $_.Speed } else { 0 }))
    ip = if ($pip) { [string]$pip } else { '' }
    metric = if ($ifMetric) { [int]$ifMetric } else { 999 }
  }
} | Sort-Object metric)

if (-not $primary -and $phys.Count -gt 0) {
  $p0 = $phys[0]
  [pscustomobject]@{
    found = $true
    name = $p0.name; desc = $p0.desc; pmedia = $p0.pmedia; virt = $false
    link = $p0.link; speedBps = $p0.speedBps; ip = ''; gw = ''
    phys = $phys
  } | ConvertTo-Json -Compress -Depth 3
} elseif ($primary) {
  [pscustomobject]@{
    found = $true
    name = [string]$primary.Name
    desc = [string]$primary.InterfaceDescription
    pmedia = [string]$primary.PhysicalMediaType
    virt = [bool]$primary.Virtual
    link = [string]$primary.LinkSpeed
    speedBps = [uint64]($(if ($primary.Speed) { $primary.Speed } else { 0 }))
    ip = $ip
    gw = $gw
    phys = $phys
  } | ConvertTo-Json -Compress -Depth 3
} else {
  [pscustomobject]@{ found = $false; phys = @() } | ConvertTo-Json -Compress
}
"#;

    let out = win_util::run_powershell_utf8(ps)?;
    let v: Value = serde_json::from_str(out.stdout.trim()).unwrap_or_else(|_| Value::Null);
    if v["found"].as_bool() != Some(true) {
        return Ok(ActiveNetRouteInfo {
            kind: "offline".into(),
            kind_label: "未检测到联网".into(),
            adapter_name: "-".into(),
            adapter_desc: "当前没有已连接的默认网络出口".into(),
            link_speed: "-".into(),
            link_speed_mbps: None,
            ipv4: String::new(),
            gateway: String::new(),
            wifi_ssid: None,
            wifi_signal_pct: None,
            wifi_standard: None,
            underlying_label: None,
            proxy_enabled,
            proxy_server,
            warning: Some("请检查网线是否插好或 Wi-Fi 是否已连接。".into()),
        });
    }

    let name = v["name"].as_str().unwrap_or("").to_string();
    let desc = v["desc"].as_str().unwrap_or("").to_string();
    let pmedia = v["pmedia"].as_str().unwrap_or("");
    let is_virt = v["virt"].as_bool().unwrap_or(false);
    let link_speed = v["link"].as_str().unwrap_or("").to_string();
    let speed_bps = v["speedBps"].as_u64().unwrap_or(0);
    let speed_mbps = if speed_bps > 0 {
        Some(speed_bps / 1_000_000)
    } else {
        None
    };

    let mut kind = classify_adapter_kind(&name, &desc, pmedia, is_virt);
    let mut final_link_speed = link_speed.clone();
    let mut final_speed_mbps = speed_mbps;
    let mut final_adapter_name = name.clone();
    let mut final_adapter_desc = desc.clone();
    let mut final_ipv4 = v["ip"].as_str().unwrap_or("").to_string();
    let mut underlying_label = None;
    let mut is_tun_active = false;

    // If primary default route is a TUN/VPN adapter (e.g. singbox_tun / Clash Meta / WireGuard),
    // promote the real physical adapter (Ethernet vs Wi-Fi) and its genuine link speed (ignoring fake 100 Gbps TUN speed),
    // while keeping a clear TUN/VPN label so the user sees BOTH "网线/Wi-Fi" AND "正在走代理/TUN"!
    if kind == "vpn" {
        is_tun_active = true;
        let phys_arr = match &v["phys"] {
            Value::Array(a) => a.clone(),
            o @ Value::Object(_) => vec![o.clone()],
            _ => vec![],
        };
        if let Some(p0) = phys_arr.first() {
            let pn = p0["name"].as_str().unwrap_or("");
            let pd = p0["desc"].as_str().unwrap_or("");
            let pm = p0["pmedia"].as_str().unwrap_or("");
            let pl = p0["link"].as_str().unwrap_or("");
            let ps_bps = p0["speedBps"].as_u64().unwrap_or(0);
            let pk = classify_adapter_kind(pn, pd, pm, false);
            if pk == "ethernet" || pk == "wifi" {
                kind = pk;
                final_adapter_name = pn.to_string();
                final_adapter_desc = pd.to_string();
                final_link_speed = pl.to_string();
                final_speed_mbps = if ps_bps > 0 { Some(ps_bps / 1_000_000) } else { None };
                if let Some(pip) = p0["ip"].as_str().filter(|s| !s.is_empty()) {
                    final_ipv4 = pip.to_string();
                }
                underlying_label = Some(format!("经由 TUN/VPN 代理 ({name})"));
            }
        }
    }

    let kind_label = match kind {
        "ethernet" => "有线网线",
        "wifi" => "Wi-Fi 无线",
        "vpn" => "VPN / 代理虚拟网卡 (TUN)",
        _ => "其他网络连接",
    };

    let (wifi_ssid, wifi_signal_pct, wifi_standard) = if kind == "wifi" {
        win_util::run_hidden_oem("netsh.exe", &["wlan", "show", "interfaces"])
            .map(|o| parse_active_wifi_interface(&o.stdout))
            .unwrap_or((None, None, None))
    } else {
        (None, None, None)
    };

    let mut warning = None;
    if kind == "ethernet" {
        if let Some(m) = final_speed_mbps {
            if m > 0 && m <= 100 {
                warning = Some("检测到当前网线协商速率仅 100 Mbps！如果你办理了 200M/500M/千兆宽带，请检查网线（需超五类/六类）或路由器网口。".into());
            }
        }
    } else if kind == "wifi" {
        if let Some(sig) = wifi_signal_pct {
            if sig < 55 {
                warning = Some(format!("当前 Wi-Fi 信号偏弱（{sig}%），可能会明显拖慢测速与游戏延迟。"));
            }
        }
    }
    if warning.is_none() && (proxy_enabled || is_tun_active) {
        warning = Some(
            if is_tun_active {
                format!("当前开启了 TUN/VPN 虚拟网卡（{name}）：国内直连节点通常走你的真实宽带，海外节点（如 Cloudflare）通常会走代理线路。")
            } else {
                "当前开启了系统代理，测速流量会自动遵循代理设置（若测直连家宽请先临时关闭代理）。".into()
            },
        );
    }

    Ok(ActiveNetRouteInfo {
        kind: kind.into(),
        kind_label: kind_label.into(),
        adapter_name: final_adapter_name,
        adapter_desc: final_adapter_desc,
        link_speed: final_link_speed,
        link_speed_mbps: final_speed_mbps,
        ipv4: final_ipv4,
        gateway: v["gw"].as_str().unwrap_or("").to_string(),
        wifi_ssid,
        wifi_signal_pct,
        wifi_standard,
        underlying_label,
        proxy_enabled: proxy_enabled || is_tun_active,
        proxy_server: if !proxy_server.is_empty() {
            proxy_server
        } else if is_tun_active {
            name
        } else {
            String::new()
        },
        warning,
    })
}

pub fn validate_node_id(raw: &str) -> AppResult<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok("auto"),
        "aliyun" => Ok("aliyun"),
        "tencent" => Ok("tencent"),
        "huawei" => Ok("huawei"),
        "ustc" => Ok("ustc"),
        "tuna" => Ok("tuna"),
        "cloudflare" => Ok("cloudflare"),
        _ => Err(AppError::InvalidInput(format!("不支持的测速节点: {raw}"))),
    }
}

pub fn classify_bandwidth(mbps: f64) -> (&'static str, &'static str) {
    if mbps >= 1500.0 {
        ("约 2000M / 2.5G 宽带", "顶级超千兆体验：下载 10 GB 游戏仅需约 40–50 秒。")
    } else if mbps >= 750.0 {
        ("约 1000M 千兆宽带", "满血千兆水平：多台设备同时 4K 观影与大型文件下载都非常轻松。")
    } else if mbps >= 600.0 {
        ("约 500M–1000M 高速宽带", "非常快！若你办理的是千兆宽带，换个测速服务器或避开晚高峰通常可跑上 900+ Mbps。")
    } else if mbps >= 400.0 {
        ("约 500M 宽带", "高速宽带：4K/HDR 蓝光流媒体秒开，大文件下载很快。")
    } else if mbps >= 220.0 {
        ("约 300M 宽带", "主流畅快宽带：日常办公、4K 视频、网游更新都很顺畅。")
    } else if mbps >= 140.0 {
        ("约 200M 宽带", "流畅宽带：高清直播、视频会议与在线观影无压力。")
    } else if mbps >= 70.0 {
        ("约 100M 宽带", "标准百兆水平（若你办理了千兆宽带，请检查网线是否为超五类/六类或路由协商速率）。")
    } else if mbps >= 30.0 {
        ("约 50M 宽带", "够用水平：可流畅看 1080P/部分 4K，如实际套餐更高建议换个测速节点复测。")
    } else if mbps > 0.0 {
        ("低于 50M（偏慢）", "当前节点速率偏低，可能受该节点线路拥堵、Wi-Fi 信号或代理影响，建议切换节点复测。")
    } else {
        ("未测出有效速率", "未能成功拉取测速数据，请检查网络连接或切换其他节点。")
    }
}

pub fn list_speedtest_history(store: &Store) -> Vec<SpeedTestResult> {
    store
        .get_kv(SPEEDTEST_HISTORY_KV)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<SpeedTestResult>>(&s).ok())
        .unwrap_or_default()
}

pub fn clear_speedtest_history(store: &Store) -> AppResult<()> {
    store.set_kv(SPEEDTEST_HISTORY_KV, "[]")
}

fn save_speedtest_record(store: &Store, item: &SpeedTestResult) {
    let mut list = list_speedtest_history(store);
    list.insert(0, item.clone());
    list.truncate(MAX_HISTORY_ITEMS);
    if let Ok(json_str) = serde_json::to_string(&list) {
        let _ = store.set_kv(SPEEDTEST_HISTORY_KV, &json_str);
    }
}

/// Strictly opt-in outbound broadband speed test triggered only by explicit user click.
/// Streams responses into a discarded in-memory buffer (writes zero bytes to disk).
pub fn run_speed_test(
    store: &Store,
    node_id: &str,
    duration_secs: u32,
    include_upload: bool,
) -> AppResult<SpeedTestResult> {
    let valid_node = validate_node_id(node_id)?;
    let dur = duration_secs.clamp(3, 12);
    let active_conn = detect_active_connection_info().ok();
    let do_upload = if include_upload && valid_node == "cloudflare" {
        "$true"
    } else {
        "$false"
    };

    // Compile tiny in-memory C# helper inside Windows PowerShell 5.1 (.NET Framework 4.8) so 4 concurrent
    // async streams can accurately saturate 100M / 500M / 1000M+ fiber without PowerShell loop overhead.
    let ps = format!(
        r#"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
[Net.ServicePointManager]::DefaultConnectionLimit = 16
Add-Type -AssemblyName System.Net.Http

$code = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Threading;
using System.Threading.Tasks;

public static class PcSpeedProbe {{
    public class ProbeOut {{
        public string nodeId;
        public string nodeLabel;
        public string host;
        public double latencyMs;
        public double jitterMs;
        public double dlMbps;
        public double dlPeakMbps;
        public long dlBytes;
        public double dlSecs;
        public double ulMbps;
        public long ulBytes;
        public bool ulTested;
        public double[] samples;
        public string note;
    }}

    private static HttpClient CreateClient(int timeoutSec) {{
        var handler = new HttpClientHandler {{
            AllowAutoRedirect = true,
            AutomaticDecompression = DecompressionMethods.None,
            UseProxy = true
        }};
        var client = new HttpClient(handler);
        client.Timeout = TimeSpan.FromSeconds(timeoutSec);
        client.DefaultRequestHeaders.UserAgent.ParseAdd("Mozilla/5.0 PCControl-SpeedTest/1.0");
        client.DefaultRequestHeaders.CacheControl = new CacheControlHeaderValue {{ NoCache = true, NoStore = true }};
        return client;
    }}

    public static double PingOnce(HttpClient client, string url) {{
        var sw = Stopwatch.StartNew();
        using (var req = new HttpRequestMessage(HttpMethod.Head, url))
        using (var resp = client.SendAsync(req, HttpCompletionOption.ResponseHeadersRead).GetAwaiter().GetResult()) {{
            sw.Stop();
            if ((int)resp.StatusCode >= 400 && resp.StatusCode != HttpStatusCode.MethodNotAllowed) {{
                throw new Exception("HTTP " + (int)resp.StatusCode);
            }}
            return sw.Elapsed.TotalMilliseconds;
        }}
    }}

    public static ProbeOut Run(string nodeId, string nodeLabel, string[] urls, int durationSec, long maxBytes, bool testUpload, string uploadUrl) {{
        using (var client = CreateClient(Math.Max(10, durationSec + 6))) {{
            string chosenUrl = null;
            var rtts = new List<double>();
            foreach (var u in urls) {{
                try {{
                    // Warm-up connection + verify URL exists
                    double first = PingOnce(client, u);
                    chosenUrl = u;
                    for (int i = 0; i < 3; i++) {{
                        try {{ rtts.Add(PingOnce(client, u)); }} catch {{}}
                    }}
                    if (rtts.Count == 0) rtts.Add(first);
                    break;
                }} catch {{}}
            }}
            if (chosenUrl == null) {{
                throw new Exception("该节点当前所有测速地址均无法连通（可能网络中断或被防火墙/代理拦截）");
            }}

            double avgRtt = rtts.Average();
            double jitter = 0;
            if (rtts.Count >= 2) {{
                double sumDiff = 0;
                for (int i = 1; i < rtts.Count; i++) sumDiff += Math.Abs(rtts[i] - rtts[i - 1]);
                jitter = sumDiff / (rtts.Count - 1);
            }}

            long totalBytes = 0;
            var cts = new CancellationTokenSource(TimeSpan.FromSeconds(durationSec));
            var sw = Stopwatch.StartNew();
            var samples = new List<double>();

            var sampler = Task.Run(async () => {{
                long prev = 0;
                double prevSec = 0;
                while (!cts.IsCancellationRequested) {{
                    try {{ await Task.Delay(300, cts.Token); }} catch {{ break; }}
                    long cur = Interlocked.Read(ref totalBytes);
                    double curSec = sw.Elapsed.TotalSeconds;
                    double dt = curSec - prevSec;
                    if (dt > 0.05) {{
                        double mbps = ((cur - prev) * 8.0) / (dt * 1000000.0);
                        samples.Add(Math.Round(mbps, 2));
                        prev = cur;
                        prevSec = curSec;
                    }}
                    if (cur >= maxBytes) {{
                        cts.Cancel();
                        break;
                    }}
                }}
            }});

            int workers = 4;
            var tasks = new List<Task>();
            for (int w = 0; w < workers; w++) {{
                tasks.Add(Task.Run(async () => {{
                    var buf = new byte[65536];
                    int errors = 0;
                    while (!cts.IsCancellationRequested && Interlocked.Read(ref totalBytes) < maxBytes && errors < 3) {{
                        try {{
                            using (var req = new HttpRequestMessage(HttpMethod.Get, chosenUrl))
                            using (var resp = await client.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, cts.Token)) {{
                                if (!resp.IsSuccessStatusCode) {{ errors++; continue; }}
                                using (var stream = await resp.Content.ReadAsStreamAsync()) {{
                                    while (!cts.IsCancellationRequested && Interlocked.Read(ref totalBytes) < maxBytes) {{
                                        int n = await stream.ReadAsync(buf, 0, buf.Length, cts.Token);
                                        if (n <= 0) break;
                                        Interlocked.Add(ref totalBytes, n);
                                    }}
                                }}
                            }}
                        }} catch (OperationCanceledException) {{
                            break;
                        }} catch {{
                            errors++;
                        }}
                    }}
                }}));
            }}

            Task.WhenAll(tasks).GetAwaiter().GetResult();
            cts.Cancel();
            try {{ sampler.GetAwaiter().GetResult(); }} catch {{}}
            sw.Stop();

            double elapsed = Math.Max(0.1, sw.Elapsed.TotalSeconds);
            long finalBytes = Interlocked.Read(ref totalBytes);
            double dlMbps = (finalBytes * 8.0) / (elapsed * 1000000.0);
            double peak = samples.Count > 0 ? samples.Max() : dlMbps;
            if (samples.Count >= 4) {{
                // Blend steady-state mean (ignore initial TCP slow-start slice) when longer sample exists
                var steady = samples.Skip(1).ToArray();
                double steadyAvg = steady.Average();
                if (steadyAvg > dlMbps) dlMbps = steadyAvg;
            }}

            double ulMbps = 0;
            long ulBytes = 0;
            bool ulOk = false;
            string note = null;
            if (testUpload && !string.IsNullOrEmpty(uploadUrl)) {{
                try {{
                    var payload = new byte[4 * 1024 * 1024];
                    var usw = Stopwatch.StartNew();
                    using (var content = new ByteArrayContent(payload)) {{
                        content.Headers.ContentType = new MediaTypeHeaderValue("application/octet-stream");
                        using (var uresp = client.PostAsync(uploadUrl, content).GetAwaiter().GetResult()) {{
                            usw.Stop();
                            if (uresp.IsSuccessStatusCode) {{
                                ulBytes = payload.Length;
                                ulMbps = (ulBytes * 8.0) / (Math.Max(0.05, usw.Elapsed.TotalSeconds) * 1000000.0);
                                ulOk = true;
                            }} else {{
                                note = "上传测速返回 HTTP " + (int)uresp.StatusCode;
                            }}
                        }}
                    }}
                }} catch (Exception ex) {{
                    note = "上传测速跳过：" + ex.Message;
                }}
            }}

            return new ProbeOut {{
                nodeId = nodeId,
                nodeLabel = nodeLabel,
                host = new Uri(chosenUrl).Host,
                latencyMs = Math.Round(avgRtt, 1),
                jitterMs = Math.Round(jitter, 1),
                dlMbps = Math.Round(dlMbps, 2),
                dlPeakMbps = Math.Round(peak, 2),
                dlBytes = finalBytes,
                dlSecs = Math.Round(elapsed, 2),
                ulMbps = Math.Round(ulMbps, 2),
                ulBytes = ulBytes,
                ulTested = ulOk,
                samples = samples.ToArray(),
                note = note
            }};
        }}
    }}
}}
'@

if (-not ('PcSpeedProbe' -as [type])) {{
    Add-Type -TypeDefinition $code -ReferencedAssemblies @('System.Net.Http', 'System.Core')
}}

$catalog = @{{
  aliyun = @{{ label='阿里云开源镜像站'; urls=@('https://mirrors.aliyun.com/ubuntu/ls-lR.gz','https://mirrors.aliyun.com/debian/ls-lR.gz'); ul='' }}
  tencent = @{{ label='腾讯云软件源镜像'; urls=@('https://mirrors.cloud.tencent.com/ubuntu/ls-lR.gz','https://mirrors.cloud.tencent.com/debian/ls-lR.gz'); ul='' }}
  huawei = @{{ label='华为云开源镜像站'; urls=@('https://mirrors.huaweicloud.com/ubuntu/ls-lR.gz','https://mirrors.huaweicloud.com/debian/ls-lR.gz'); ul='' }}
  ustc = @{{ label='中科大开源镜像站'; urls=@('https://mirrors.ustc.edu.cn/ubuntu/ls-lR.gz','https://mirrors.ustc.edu.cn/debian/ls-lR.gz'); ul='' }}
  tuna = @{{ label='清华大学 TUNA 镜像'; urls=@('https://mirrors.tuna.tsinghua.edu.cn/ubuntu/ls-lR.gz','https://mirrors.tuna.tsinghua.edu.cn/debian/ls-lR.gz'); ul='' }}
  cloudflare = @{{ label='Cloudflare 全球测速'; urls=@('https://speed.cloudflare.com/__down?bytes=25000000'); ul='https://speed.cloudflare.com/__up' }}
}}

$target = '{valid_node}'
if ($target -eq 'auto') {{
  # Prefer mirrors that rarely throttle consumer home broadband; avoid aliyun in fast-pick
  $order = @('tencent','ustc','huawei','tuna','cloudflare')
  $bestId = $null
  $bestMs = 999999.0
  $hc = New-Object System.Net.Http.HttpClient
  $hc.Timeout = [TimeSpan]::FromSeconds(3)
  $hc.DefaultRequestHeaders.UserAgent.ParseAdd('Mozilla/5.0 PCControl-SpeedTest/1.0')
  foreach ($k in $order) {{
    $u = $catalog[$k].urls[0]
    try {{
      $ms = [PcSpeedProbe]::PingOnce($hc, $u)
      if ($ms -lt $bestMs) {{
        $bestMs = $ms
        $bestId = $k
      }}
      if ($k -eq 'tencent' -and $ms -lt 85) {{ break }}
    }} catch {{}}
  }}
  $hc.Dispose()
  if (-not $bestId) {{ $bestId = 'tencent' }}
  $target = $bestId
}}

$info = $catalog[$target]
$res = [PcSpeedProbe]::Run($target, $info.label, [string[]]$info.urls, {dur}, [int64](600 * 1024 * 1024), {do_upload}, $info.ul)
$res | ConvertTo-Json -Compress -Depth 3
"#
    );

    let out = win_util::run_powershell_utf8(&ps)?;
    if out.code != 0 {
        let err = if !out.stderr.trim().is_empty() {
            out.stderr.trim()
        } else {
            out.stdout.trim()
        };
        let short = err.lines().next().unwrap_or(err);
        return Err(AppError::System(format!("测速失败：{short}")));
    }

    let v: Value = serde_json::from_str(out.stdout.trim())
        .map_err(|e| AppError::System(format!("解析测速结果失败: {e}")))?;

    let dl_mbps = v["dlMbps"].as_f64().unwrap_or(0.0).max(0.0);
    let dl_peak = v["dlPeakMbps"].as_f64().unwrap_or(dl_mbps).max(dl_mbps);
    let dl_mbs = (dl_mbps / 8.0 * 100.0).round() / 100.0;
    let ul_tested = v["ulTested"].as_bool().unwrap_or(false);
    let ul_mbps = if ul_tested {
        Some(v["ulMbps"].as_f64().unwrap_or(0.0).max(0.0))
    } else {
        None
    };
    let ul_mbs = ul_mbps.map(|u| (u / 8.0 * 100.0).round() / 100.0);
    let samples: Vec<f64> = v["samples"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let (tier, verdict) = classify_bandwidth(dl_mbps);

    let (conn_kind, conn_summary, conn_proxy) = match active_conn {
        Some(c) => {
            let mut short = match c.kind.as_str() {
                "ethernet" => format!("网线 · {}", c.link_speed),
                "wifi" => {
                    let s = c.wifi_ssid.as_deref().unwrap_or("Wi-Fi");
                    format!("Wi-Fi ({s}) · {}", c.link_speed)
                }
                _ => c.kind_label.clone(),
            };
            if c.underlying_label.is_some() {
                short.push_str(" + TUN代理");
            } else if c.proxy_enabled {
                short.push_str(" + 代理");
            }
            (Some(c.kind), Some(short), Some(c.proxy_enabled))
        }
        None => (None, None, None),
    };

    let record = SpeedTestResult {
        id: Uuid::new_v4().to_string(),
        tested_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        node_id: v["nodeId"].as_str().unwrap_or(valid_node).to_string(),
        node_label: v["nodeLabel"].as_str().unwrap_or(valid_node).to_string(),
        endpoint_host: v["host"].as_str().unwrap_or("").to_string(),
        latency_ms: v["latencyMs"].as_f64().unwrap_or(0.0),
        jitter_ms: v["jitterMs"].as_f64().unwrap_or(0.0),
        download_mbps: dl_mbps,
        download_peak_mbps: dl_peak,
        download_mb_per_sec: dl_mbs,
        download_bytes: v["dlBytes"].as_u64().unwrap_or(0),
        download_secs: v["dlSecs"].as_f64().unwrap_or(dur as f64),
        upload_mbps: ul_mbps,
        upload_mb_per_sec: ul_mbs,
        upload_bytes: v["ulBytes"].as_u64().unwrap_or(0),
        samples_mbps: samples,
        bandwidth_tier: tier.into(),
        friendly_verdict: verdict.into(),
        note: v["note"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string),
        connection_kind: conn_kind,
        connection_summary: conn_summary,
        proxy_enabled: conn_proxy,
    };

    save_speedtest_record(store, &record);
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_allowlist_rejects_arbitrary_urls() {
        assert_eq!(validate_node_id("auto").unwrap(), "auto");
        assert_eq!(validate_node_id("Cloudflare").unwrap(), "cloudflare");
        assert!(validate_node_id("http://127.0.0.1/evil").is_err());
    }

    #[test]
    fn bandwidth_tier_classification() {
        assert!(classify_bandwidth(940.0).0.contains("1000M"));
        assert!(classify_bandwidth(688.0).0.contains("500M–1000M"));
        assert!(classify_bandwidth(480.0).0.contains("500M"));
        assert!(classify_bandwidth(95.0).0.contains("100M"));
    }

    #[test]
    fn parses_zh_cn_wifi_interface_and_classifies_adapters() {
        let sample = "
            名称                   : WLAN
            状态                   : 已连接
            SSID                   : MyHome_5G
            BSSID                  : aa:bb:cc:dd:ee:ff
            无线电类型             : 802.11be
            信号                   : 92%
        ";
        let (ssid, sig, radio) = parse_active_wifi_interface(sample);
        assert_eq!(ssid.as_deref(), Some("MyHome_5G"));
        assert_eq!(sig, Some(92));
        assert_eq!(radio.as_deref(), Some("Wi-Fi 7 (802.11be)"));
        assert_eq!(classify_adapter_kind("以太网", "Intel(R) I226-V", "802.3", false), "ethernet");
        assert_eq!(classify_adapter_kind("WLAN", "MediaTek Wi-Fi 7 MT7925", "Native 802.11", false), "wifi");
        assert_eq!(classify_adapter_kind("Meta", "Wintun Userspace Tunnel", "Unspecified", true), "vpn");
    }
}
