<div align="center">

<a href="https://github.com/Hukerr/windeck/releases/latest">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/hero-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/hero-light.svg" />
    <img src="./docs/assets/hero-dark.svg" alt="WinDeck — The Native Command Deck for Windows 11" width="100%" />
  </picture>
</a>

<br /><br />

<p>
  <a href="https://github.com/Hukerr/windeck/releases/latest"><img src="https://img.shields.io/github/v/release/Hukerr/windeck?style=flat-square&label=RELEASE&color=0071e3&labelColor=0f1624" alt="Latest Release" /></a>
  <img src="https://img.shields.io/badge/PLATFORM-WINDOWS%2011%20x64-16a34a?style=flat-square&labelColor=0f1624" alt="Windows 11 x64" />
  <img src="https://img.shields.io/badge/TAURI%20v2-RUST%201.93-d97706?style=flat-square&labelColor=0f1624" alt="Tauri v2 + Rust" />
  <img src="https://img.shields.io/badge/UI-SVELTE%205%20%C2%B7%20TS-6d5dfc?style=flat-square&labelColor=0f1624" alt="Svelte 5 + TypeScript" />
  <img src="https://img.shields.io/badge/TRAY-~0.95%20MB%20WS-0ea5e9?style=flat-square&labelColor=0f1624" alt="Tray ~0.95 MB" />
  <img src="https://img.shields.io/badge/TESTS-128%20PASSED-22c55e?style=flat-square&labelColor=0f1624" alt="128 Unit Tests Passed" />
  <a href="https://github.com/Hukerr/windeck/releases"><img src="https://img.shields.io/github/downloads/Hukerr/windeck/total?style=flat-square&label=DOWNLOADS&color=475569&labelColor=0f1624" alt="Total Downloads" /></a>
</p>

<p>
  <strong>
    <a href="#下载与快速上手">立即下载</a>
    &nbsp;&nbsp;·&nbsp;&nbsp;
    <a href="#核心特性">核心特性</a>
    &nbsp;&nbsp;·&nbsp;&nbsp;
    <a href="#实测性能">实测性能</a>
    &nbsp;&nbsp;·&nbsp;&nbsp;
    <a href="#功能矩阵">功能矩阵</a>
    &nbsp;&nbsp;·&nbsp;&nbsp;
    <a href="#安全架构与边界">安全架构</a>
    &nbsp;&nbsp;·&nbsp;&nbsp;
    <a href="#从源码构建">从源码构建</a>
  </strong>
</p>

</div>

<br />

> **把秩序还给 Windows 11。**  
> 将分散在「设置、旧版控制面板、注册表、任务管理器、服务、计划任务、设备管理器与命令行」中的高频控制与维护能力，收束进一块 **原生 Win32 驱动、液态玻璃质感、极低托盘占用、全量可审计回滚** 的本地控制台。

---

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🪟 液态玻璃 & 双模式体验</h3>
      <p>原生 Windows 11 DWM <code>Acrylic / Mica</code> 透底渲染，提供深色 / 浅色 / 跟随系统与 3 套暗色氛围调性（<code>Dusk</code> · <code>Titanium</code> · <code>Warm</code>）。全站一键切换 <strong>简单模式（大白话，隐藏 GUID/注册表）</strong> 与 <strong>专业模式</strong>。</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ 智能 CPU 防卡顿守护（ProBalance）</h3>
      <p>纯 Rust 后台常驻（低载时仅做微秒级 <code>GetSystemTimes</code> 采样）。按<strong>进程名分组</strong>精准拦截 <code>24× rustc.exe</code> 等高并发编译集群，自动降权并<strong>预留前 N 个高速核心</strong>给桌面与鼠标；退出或回落自动全量还原（含 <code>create_time</code> 防 PID 复用校验）。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔍 一键卡顿真凶诊断</h3>
      <p>单次系统调用 <code>NtQuerySystemInformation(5)</code> 透视全系统进程，<strong>免 PowerShell、免提权</strong>即可直接读取受 PPL 保护的 <code>MsMpEng.exe</code> 与 <code>Memory Compression</code> 压缩内存；支持 CPU / 提交内存 / 物理内存 / 磁盘 I/O 四维分组排行与常见鼠标钩子进程提示。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🧠 连续内存守护 & 原生悬浮球</h3>
      <p>实时 SVG 内存曲线、防抖 + 冷却阈值自动释放、高提交/低阈值防换页提醒。内置<strong>纯 Rust Win32 分层毛玻璃桌面悬浮球</strong>，支持 <code>PER_MONITOR_AWARE_V2</code> 跨屏 4K 自适应缩放，关闭主窗口后仍可轻量常驻桌面。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🌐 双通道隔离公网 IP 监控</h3>
      <p>国内直连（CN）与海外/代理出口（Global）严格分通道探测、<strong>零跨区回退</strong>；原生 Win32 <code>GetIfTable2</code> 优先识别物理有线 / Wi-Fi 网卡并标注 <code>TUN</code> 覆盖层徽章。另内置 4 路并发 HTTPS 一键宽带测速。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🖥️ CCD 多屏拓扑 & 15s 防黑屏</h3>
      <p>等比例 2D 多屏分布图 + 原生 Win32 大号屏幕标识浮层；基于硬件路径精准保存/切换多屏布局（支持不闪屏勾选建档、跨双显卡相对坐标、<strong>15 秒防黑屏自动还原</strong>），外加并行 DDC/CI 硬件亮度与 WASAPI 单应用混音。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🩺 零 PowerShell 体检 & 跨页任务中心</h3>
      <p>综合体检 5 路 <code>powershell.exe</code> 全面迁移至原生 Win32/COM（<code>wevtapi</code> · <code>ITaskService</code> · <code>IWbemLocator</code> · <code>IOCTL</code> · <code>FindFirstFileExW</code>），支持单飞去重、流式步骤耗时与 45s 预热快照；8 类长任务切页或进托盘不中断。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🛡️ 轻量驻留 & 应用内安全更新</h3>
      <p>关闭窗口默认<strong>彻底销毁 WebView2</strong> 并回收 SQLite 页缓存与工作集，托盘常驻仅 <code>~0.95 MB</code> 工作集。内置更新器采用固定 WinHTTP 白名单 + 常量时间 SHA-256 + PE <code>MZ</code> 校验，便携版一键无缝替换重启。</p>
    </td>
  </tr>
</table>

---

## 实测性能

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/benchmark-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/benchmark-light.svg" />
    <img src="./docs/assets/benchmark-dark.svg" alt="WinDeck Native Win32/COM Measured Benchmark" width="100%" />
  </picture>
</div>

<details>
<summary><strong>查看分项实测明细（Win11 Pro 26300 · Core Ultra 9 285K）</strong></summary>

| 指标 | 旧版 PowerShell 并发 | WinDeck 原生 Win32 / COM | 变化幅度 |
| --- | ---: | ---: | ---: |
| 体检并发子进程数 | `6`（5× `powershell.exe` + `pnputil`） | **`1`**（仅 `pnputil.exe`） | `-83.3%` |
| 子进程峰值工作集 (`WorkingSet`) | `364.8 MB` | **`5.4 MB`** | **`-98.5%`** |
| 子进程峰值私有内存 (`PrivateRAM`) | `306.4 MB` | **`1.2 MB`** | **`-99.6%`** |
| 含宿主进程总峰值内存 | `364.8 MB WS / 306.4 MB Priv` | **`27.3 MB WS / 6.3 MB Priv`** | **`-92.5% / -97.9%`** |
| 前 5 项非缓存体检耗时 | `2,519 ms` | **`223 ms`** | **`~11.3×`** |
| 完整 6 项热缓存体检耗时 | — | **`282–293 ms`** | 还原点 `0ms` · 磁盘 `1ms` · 驱动 `75ms` · 崩溃 `75ms` |
| 活跃驱动注册表枚举校验 | `44` 项 (`1,625–1,986 ms`) | **`45` 项 (`~1–2 ms`)** | `OnlyWmi(0)` 零漏判，更保守 |
| 关闭窗口后纯 Rust 托盘常驻 | — | **`~0.95 MB WS / ~2.46 MB Priv`** | 零子进程 · 默认 `0 Hz` 轮询 |

> 注：以上基于 Debug 未优化构建实测；冷 NTFS 页面缓存下的首次全量应用缓存遍历受物理磁盘 I/O 制约（约 `5.2–6.8 s`），前 5 项仍会在 `0–263 ms` 内流式呈现。

</details>

---

## 功能矩阵

全应用划分为 **14 个按需懒加载路由（A–M + 设置）、70+ 真实可用子功能**，按 `Ctrl + K` 可随时全局模糊搜索直达。

| 分组 | 模块 | 代号 | 核心能力摘要 |
| --- | --- | :---: | --- |
| **核心控制** | **总览与场景** | `I` | 12 列 Bento 实时仪表盘、**自定义首页组件与区块布局（13 类卡片 / 梯子流量卡 / 绿色工具直启 / 拖拽调序改宽）**、4 大守护快捷开关、场景方案一键切换、一键综合体检 |
| | **开机自启动** | `A` | 7 大来源聚合（注册表 / 启动目录 / 计划任务 / MSIX & UWP）、`StartupApproved` 同步、软禁用回滚、延迟/管理员自启 |
| | **电源与休眠唤醒** | `B` | 电源方案与卓越性能解锁、AC 超时 / 休眠 / 快速启动、单设备唤醒防误触、临时防休眠（咖啡因）、Win11 **EcoQoS** 效率模式 |
| | **定时开关机与唤醒** | `C` | 倒计时电源动作、一键直进 UEFI BIOS、周期托管任务（进程白名单顺延）、S3/S4 定时唤醒、**NTP 校时与延迟探测** |
| **系统管理** | **服务与计划任务** | `D` | 原生 SCM 服务枚举、微软核心服务硬锁隔离、启动类型切换快照回滚、第三方驻留更新任务集中管理 |
| | **网络与远程连接** | `E` | **梯子/代理分软件实时流量统计与 SQLite 历史排行（ETW / 离线 APNIC 分流 / Clash API）**、**双通道 IP 变更监控**、**4 路并发一键宽带测速**、**原生 ICMP 连续 Ping / 路由抖动图**、DNS 测速与切换、Hosts 分组、Wi-Fi 密码查看、端口查杀、RDP & WOL |
| | **显示、声音与自检** | `F` | 2D 多屏分布图、原生屏幕标识浮层、**CCD 多屏布局存档（15s 防黑屏）**、DDC/CI 硬件亮度、WASAPI **单应用混音与输出路由**、**蓝牙 & 2.4G 外设电量（热插拔自动识别 + 低电提醒）**、坏点/键盘测试 |
| | **软件、驱动与组件** | `K` | WinGet 批量升级 / 搜索安装 / JSON 装机迁移、**Win11 预装 UWP 分级精简**、DriverStore 旧驱动清理与一键备份、运行库检测 |
| **进阶调优** | **硬件、磁盘与清理** | `L` | **CPU 防卡顿守护 & 卡顿真凶诊断**、**Cargo 并发核数**、**连续内存守护**、免管理员 NVMe SMART IOCTL & TRIM、大文件分析、缓存清理 |
| | **实用工具箱** | `M` | 文件占用解锁（File Locksmith）、窗口置顶/透明/无边框/穿透、**鼠标锁定抓凶与解锁 (`ClipCursor` + 全局热键)**、**屏幕取色器 / 系统字体预览 / 剪贴板急救**、外部绿色工具收录 |
| | **系统偏好与修复** | `H` | **Win10 经典右键菜单（兼容 Win11 21H2–26H2 双引擎）与 26H2 原生菜单微调**、右键固定「在终端中打开」、**DISM / SFC / WinSxS 一键修复**、环境变量 & PATH 去重、HAGS/MPO/WSL2 `.wslconfig` |
| | **安全与更新策略** | `G` | UAC 等级、暂停更新与防重启、**Defender 编译白名单（一键发现开发目录）**、AI / Copilot / Recall / 广告去噪、流氓证书拦截 |
| **安全底座** | **审计、回滚与蓝屏** | `J` | SQLite WAL 全量操作审计与**一键回滚**、系统还原点创建、**BSOD Minidump 与事件日志中文停机码解读** |
| | **软件设置** | `⚙` | Liquid Glass 主题与透底材质、关窗销毁 WebView2 策略、UAC 短时授权窗（60–1800s）、低频无打扰更新与后台预下载、配置备份导入 |

---

## 安全架构与边界

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/architecture-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/architecture-light.svg" />
    <img src="./docs/assets/architecture-dark.svg" alt="WinDeck 4-Layer Security and Rollback Architecture" width="100%" />
  </picture>
</div>

<br />

- **零监听端口 & 透明可控外联**：无内嵌后台 HTTP 监听；`ip_guard` 等后台守护默认关闭；低频更新检查仅在打开主窗口时按 `24h` 冷却查询官方 GitHub Releases（支持设置页一键降为仅检查或彻底关闭），全部外网请求严格固定 HTTPS-443 域名白名单防 SSRF。
- **零任意 Shell 透传**：全部变更经由 `130` 个强类型 IPC、`91` 个 `ActionHandler`、`39` 个 `ElevatedCommand` 白名单分发，按 `read → diff → snapshot → apply → audit` 管线落盘 SQLite WAL。
- **按需 UAC 短时提权通道**：无头 `--elevated-worker` + 受 SDDL / 父 PID 校验 / 一次性焚毁令牌 / 常量时间比较（`subtle`）保护的本地命名管道，后台守护线程**绝不静默弹出 UAC**。
- **多层只读与硬锁保护**：关键内核进程、微软核心服务、活动驱动、系统核心 UWP、微信/QQ 聊天记录、Ollama / LM Studio 模型权重、WSL `.vhdx` 虚拟磁盘、整盘根目录 Defender 排除均设防误删硬锁。

<details>
<summary><strong>克制清单 — WinDeck 明确不做的事</strong></summary>

- ❌ 不集成存在内核漏洞风险的 `WinRing0` 驱动
- ❌ 不做“自动清理注册表垃圾”与制造焦虑的虚假体检跑分
- ❌ 不注入 Explorer 外壳 Hook、不捆绑推广或遥测埋点
- ❌ 不堆砌与系统控制无关的本地 AI 游乐场、音视频转码、FPS 浮层、云端跑分、虚拟局域网、硬件伪造或 ISO 制作器

</details>

---

## 下载与快速上手

前往 [**GitHub Releases (Latest)**](https://github.com/Hukerr/windeck/releases/latest) 获取最新构建（**`v0.1.17`**，需 **Windows 11 x64**，复用系统内置 WebView2）：

| 分发包 | 说明 | 体积 (`v0.1.17`) | 推荐人群 |
| --- | --- | ---: | --- |
| **`WinDeck-0.1.17-x64-setup.exe`** | 标准 NSIS 安装包（含卸载项与快捷方式） | `3.19 MB` | 首次安装 / 常规桌面用户 |
| **`WinDeck-0.1.17-x64-portable.exe`** | 单文件便携版（支持后台预下载与 SHA-256 校验自更新） | `9.39 MB` | 便携绿软 / 固定任务栏用户 |
| **`SHA256SUMS.txt`** | 上述构建产物的 SHA-256 校验清单 | `193 B` | 完整性校验 |

### 命令行快捷启动与深链

```powershell
# 启动后直接驻留纯 Rust 托盘（不创建 WebView2 窗口）
windeck.exe --minimized

# 深链直达任意模块或子标签（支持在「实用工具箱」一键生成桌面快捷方式）
windeck.exe --open hardware:cpu      # 直达 CPU 防卡顿与卡顿诊断
windeck.exe --open hardware:memory   # 直达连续内存守护
windeck.exe --open display:bluetooth # 直达蓝牙 / 2.4G 外设电量与低电量提醒
windeck.exe --open network:traffic   # 直达梯子 / 代理分软件流量统计与排行
windeck.exe --open network:ping      # 直达连续 Ping 与路由抖动图
windeck.exe --open toolbox:cursor    # 直达鼠标锁定抓凶与解锁
windeck.exe --open toolbox:utils     # 直达屏幕取色器与字体预览
windeck.exe --open security:defender # 直达 Defender 编译白名单
```

> 数据目录位于 `%LOCALAPPDATA%\WinDeck\windeck.db`（SQLite WAL 模式；首次启动自动无损兼容迁移旧版 `%LOCALAPPDATA%\PCControl\pc_control.db`）。

---

## 从源码构建

**环境要求**：Windows 11 x64 · Node.js 20+ & `pnpm` · Rust `1.82+`（MSVC 工具链，当前使用 `1.93.1`）· WebView2 Runtime（Win11 自带）

```bash
# 1. 安装前端依赖
pnpm install

# 2. 启动热重载桌面开发模式
pnpm tauri dev

# 3. 质量门禁（类型检查 + 前端构建 + 128 项 Rust 单元测试）
pnpm check
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml

# 4. 打包 Release 单文件可执行程序 / NSIS 安装包
pnpm tauri build --no-bundle
pnpm tauri build --bundles nsis
```

> 💡 **多核开发小贴士**：可在 `%USERPROFILE%\.cargo\config.toml`（或在 WinDeck 的 `CPU 防卡顿` 页一键配置）设置 `[build] jobs = <核心数-4>`，编译期间预留核心给桌面与鼠标。

<details>
<summary><strong>技术栈与项目目录总览</strong></summary>

- **桌面壳 & 原生后端**：Tauri v2 · Rust (Edition 2021) · `windows = "0.58"` · `rusqlite = "0.32"` (bundled WAL) · `parking_lot` · `subtle`
- **前端界面**：Svelte 5 (`Runes`) · TypeScript `5.8` · Vite 8 · Tailwind CSS v4 · `lucide-svelte`

```text
src/                              # Svelte 5 前端（按路由动态 import() 拆分）
├── App.svelte                    # 懒加载壳层、顶部跨页实时任务条、Ctrl+K 监听
├── app.css                       # Liquid Glass (Dark/Light/3 暗色调) 样式系统
├── components/                   # WinDeckLogo / Topbar / Sidebar / CommandPalette / ToastHost
│   └── panels/                   # CpuGuard / MemoryMonitor / IpMonitor / FloatBall / HealthCheck / SpeedTest …
├── lib/                          # types.ts / api.ts / cache.ts / catalog.ts / stores/{app,tasks}.svelte.ts
└── views/                        # 14 个按需拆分主视图
src-tauri/src/
├── main.rs                       # 最先拦截 --elevated-worker，无头模式零 WebView2 初始化
├── lib.rs                        # Tauri 入口、单实例深链转发、130 个 IPC 命令与 15 路事件桥接
├── tray.rs                       # 纯 Rust 托盘菜单、精简 WebView2 参数、关窗销毁与退出还原
├── elevation/                    # 按需 UAC 提权通道（SDDL + 父 PID + 焚毁令牌 + 常量时间校验）
└── core/                         # 零 tauri::* 依赖的纯 Rust 核心层
    ├── engine.rs / store.rs      # 统一 ActionEngine 与 SQLite WAL 快照/审计存储
    ├── actions/                  # 91 项白名单 ActionHandler 注册表
    ├── cpu_guard.rs              # ProBalance CPU 防卡顿守护、NtQuerySystemInformation 诊断、Cargo 核数
    ├── cursor_guard.rs           # ClipCursor 鼠标锁定抓凶、RegisterHotKey 急救热键与潜伏窗口快查
    ├── bluetooth.rs              # CfgMgr32 蓝牙/BLE 电量、WM_DEVICECHANGE 热插拔与低电提醒守护
    ├── wireless_hid.rs           # 纯 Rust 2.4G/USB 只读 HID 引擎（HID++ / Razer / XInput / 标准 HID）
    ├── wireless_vendors.rs       # 华硕 ROG (含 OMNI) / 赛睿 / HyperX / 海盗船 / CompX / 迈从 / Switch 驱动
    ├── ping_trace.rs             # iphlpapi 原生 ICMP 连续 Ping 与逐跳 Traceroute
    ├── quick_tools.rs            # PMv2 屏幕取色器、GDI 系统字体预览与剪贴板急救
    ├── mem_guard.rs              # 连续内存守护（抗抖动 + 冷却 + 静默深度释放策略）
    ├── ip_guard.rs               # 双通道隔离公网 IP 监控（零跨区回退 + GBK 解码）
    ├── proxy_traffic.rs          # 原生 Kernel-Network ETW + 离线 APNIC 分流 + Clash API 梯子分软件流量统计
    ├── float_ball.rs             # 纯 Rust Win32 分层毛玻璃桌面悬浮球（PER_MONITOR_AWARE_V2）
    ├── display_ccd.rs            # CCD 多屏拓扑引擎与 15s 防黑屏自动还原
    ├── specs.rs                  # 单飞 HealthCheckRunner + 45s 预热快照 + WMI COM 还原点
    └── hardware.rs / software.rs / startup.rs / power.rs / ecoqos.rs / sys_repair.rs / security.rs …
docs/assets/                      # 深/浅色自适应 SVG Logo、Hero 横幅、性能图与架构图
```

</details>

---

<div align="center">

<br />

<img src="./docs/assets/logo.svg" alt="WinDeck" width="42" height="42" />

<p><sub><strong>WINDECK</strong> — Engineered with Rust, native Win32 &amp; restraint.<br />如果这个工具帮你的 Windows 11 更干净、更顺手，欢迎点一颗 ⭐ Star 支持。</sub></p>

</div>
