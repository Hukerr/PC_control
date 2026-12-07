# WinDeck — Windows 11 轻量级系统控制中心

将分散在 Windows 11 设置、旧版控制面板、注册表、任务管理器、计划任务、服务管理器、设备管理器与命令行中的常用系统控制与维护工具，聚合到一个统一、轻量、安全、可审计回滚的本地桌面应用中。

全页面内置 **「简单模式（默认，大白话说明 + 隐藏 GUID/注册表/底层参数）| 专业模式」** 双视图切换。

## 核心亮点

- **极低常驻占用**：关闭主窗口默认**彻底销毁 WebView2**，并自动回收 SQLite 页缓存与进程工作集；纯 Rust 托盘常驻约 **0.95 MB 物理工作集（`WorkingSet`）/ 2.41 MB 私有提交内存**、`0` 子进程、`0` 后台空转轮询。
- **原生 Win32 热路径**：活跃网卡摘要（`GetIfTable2` + `GetIpAddrTable`）、电源方案名（`PowerGetActiveScheme`）、进程表（`ToolHelp32`）、服务枚举（SCM `EnumServicesStatusExW`）、多屏拓扑与屏幕标识浮层（CCD `QueryDisplayConfig` / `SetDisplayConfig` + 分层 GDI 窗口）、WASAPI 音频与 DDC/CI 亮度调节均直接走原生 Win32 API，高频查询多线程并行。
- **安全与可回滚**：
  - 零监听端口（`lan_api_enabled` 强制关闭），所有外网请求（公网 IP、宽带测速、NTP、WinGet、DISM 修复）**仅在用户手动点击时触发**。
  - 严格白名单架构（88 项 `ActionHandler`、39 项 `ElevatedCommand`、71 个 IPC 命令），**禁止任意 Shell / PowerShell / SSRF 透传**。
  - 每次变更走统一 `read -> diff -> snapshot(SQLite WAL) -> apply -> audit` 管线，支持一键回滚。
  - 按需 UAC 提权通过无头 `--elevated-worker` + 受 SDDL / 父 PID / 一次性焚毁令牌 / 常量时间校验保护的本地命名管道执行（支持 60–1800 秒滑动授权窗或严格单次授权）。
  - 核心系统服务、关键进程、微软官方证书、系统核心 UWP、活动驱动、聊天记录 / AI 模型权重 / `.vhdx` 虚拟磁盘均有只读或硬锁保护。
- **流畅现代 UI**：路由级动态 `import()` 按需拆分（主入口 JS `145 kB` / gzip `51.6 kB`）+ 侧栏悬停预取、有界 LRU + 并发去重快照缓存、深/浅双色 Fluent 质感主题、骨架屏与 GPU 合成微动效。

## 功能模块（A–M + 设置，共 14 路由）

- **总览与场景模式（I）**：本机实时状态、我的常用收藏、最近访问、一键场景方案（日常办公 / 游戏全力 / 远程无人值守 / 夜间挂机下载）、**一键综合体检**（无焦虑跑分）、快捷宽带测速入口。
- **开机自启动（A）**：聚合注册表 / 启动文件夹 / 计划任务 / UWP 7 大来源，`StartupApproved` 同步、延迟/管理员自启、中文说明与建议标签、快照回滚。
- **电源、睡眠与效率模式（B）**：电源方案切换与卓越性能解锁、AC 超时/休眠/快速启动/唤醒设备防误触、`powercfg` 诊断、Win11 后台进程 **EcoQoS** 效率模式节流。
- **定时任务与网络唤醒（C）**：定时关机/重启/睡眠/休眠/熄屏/S3-S4 定时唤醒、倒计时顺延、一键进 BIOS/恢复环境、WOL 就绪体检、NTP 时间同步与测速修复。
- **服务与计划任务（D）**：第三方/微软服务隔离管理（原生 SCM 枚举 + 核心服务保护）、预过滤计划任务管理。
- **网络、测速与远程连接（E）**：网卡/DNS/代理/Hosts 分组编辑、端口占用与进程查杀、RDP/防火墙快捷规则、WOL 唤醒、已存 Wi-Fi 密码查看、DNS 测速、公网 IP、实时流量、网络一键修复，以及 **Opt-In 4 路并发 HTTPS 一键宽带测速**（白名单预设节点 + 穿透 TUN 代理识别底层网线/Wi-Fi 与代理徽章）。
- **显示与音频（F）**：
  - **等比例 2D 多屏分布图 + 原生「标识」浮层**（全部屏幕左下角 / 单屏中央大号编号 + EDID 型号 + 同型号接口自动区分）；
  - **多屏布局存档 · 一键切换**（基于 Windows CCD 硬件路径精准开关屏、保留跨双显卡相对坐标 / 刷新率 / 硬件时序 / 旋转角度 / 复制组，支持一键存当前与**不闪屏勾选建档**、SVG 缩略图、**15 秒防黑屏自动还原**）；
  - 单屏开关（记住原位置）、分辨率/刷新率/主屏切换、并行 DDC/CI 硬件亮度与对比度、夜间护眼模式、WASAPI 音频设备与单软件音量混音器、纯色坏点/漏光自检、键盘按键与无冲测试。
- **软件、驱动与组件（K）**：已装软件列表、WinGet 搜索/更新/卸载/清单导出与迁移预览、DriverStore 驱动查看/旧驱动清理/**第三方驱动一键备份（`pnputil /export-driver`）**、Windows 可选功能与运行库检测、**Win11 预装 UWP 应用精简**（系统核心硬锁）。
- **硬件、磁盘与清理（L）**：**完整硬件配置单**（含 64 位显存读取 + TXT/Markdown 导出）、硬盘 SMART 健康度与 SSD TRIM、磁盘空间分析、应用/国产软件/AI 缓存并行清理（聊天记录/Ollama/LM Studio/WSL `.vhdx` 严格只读保护）、按需内存与 Standby 列表优化。
- **实用工具箱（M）**：文件占用解锁（Restart Manager）、窗口置顶/透明度/尺寸管理、外部绿色工具注册与快捷启动、桌面 `--open` 深链快捷方式生成、配置 JSON 备份与导入。
- **系统偏好、修复与 WSL2（H）**：环境变量全量管理、`PATH` 去重、右键菜单管理、Explorer/外观/游戏性能调优（HAGS、MPO、游戏模式、VBS/HVCI 只读检测）、存储清理、`.wslconfig` 原子读写与 WSL 关闭、**系统健康与修复**（DISM / SFC UTF-16LE 中文解码 / WinSxS / 图标缓存重建 / Windows Update 重置）。
- **安全、隐私与更新策略（G）**：UAC 级别、Windows Update 暂停与策略、Defender 排除项管理、锁屏策略、Win11 AI/广告/遥测隐私开关、不可信证书拦截管理。
- **审计回滚与崩溃日志（J）**：全量操作审计日志与快照一键回滚、系统还原点创建、**BSOD 蓝屏 Minidump 与事件日志分析**（含中文停机码词典）。
- **设置**：外观主题（跟随系统/浅色/深色）、全局简单/专业模式、托盘销毁 WebView2 策略、按需 UAC 授权模式与时长、配置导出导入。

## 技术栈

- **桌面壳 & 后端**：Tauri v2 (`Rust`, Edition 2021) + 系统内置 WebView2 + `windows = "0.58"`（原生 Win32 API）
- **前端**：Svelte 5 (`Runes`) + TypeScript + Vite 8 + Tailwind CSS v4 + `lucide-svelte`
- **本地存储**：嵌入式 SQLite（`rusqlite = "0.32"` bundled，WAL 模式，位于 `%LOCALAPPDATA%\WinDeck\windeck.db`（首次启动自动无损迁移旧版 `%LOCALAPPDATA%\PCControl\pc_control.db`））

## 常用命令

```bash
# 安装前端依赖
pnpm install

# 启动桌面端热重载开发模式
pnpm tauri dev

# 前端类型检查与构建
pnpm check
pnpm build

# Rust 单元测试
cargo test --manifest-path src-tauri/Cargo.toml

# 仅构建 Release 单文件可执行程序（不打 NSIS 安装包）
pnpm tauri build --no-bundle

# 构建 Release 与 NSIS 安装包
pnpm tauri build

# 启动时直接进入纯托盘（不创建 WebView2 窗口）
windeck.exe --minimized

# 深链直达指定模块/子页（如显示页或宽带测速）
windeck.exe --open display
windeck.exe --open network:speed
```

## 目录结构

```text
src/                          # Svelte 5 前端
  App.svelte                  # 懒加载路由壳层 + GPU 过渡动效 + Ctrl+K 监听
  app.css                     # 深/浅 Fluent 质感色板、阴影、滚动条与微动效
  components/                 # Sidebar / Topbar / CommandPalette / ToastHost / ModeToggle / SkeletonPanel
    panels/                   # 各模块拆分面板（2D 屏幕分布图、布局存档、测速、体检、修复、崩溃日志等）
  lib/                        # types.ts / api.ts / cache.ts / routes.ts / catalog.ts / format.ts / stores/
  views/                      # 14 个按需代码拆分的主视图
src-tauri/src/
  main.rs                     # 最先拦截 `--elevated-worker`，无头模式不初始化 Tauri/WebView2
  lib.rs                      # Tauri 启动入口、单实例深链转发、71 个 IPC 命令
  tray.rs                     # 托盘菜单、精简 WebView2 参数、关窗销毁与工作集回收
  core/                       # 零 `tauri::*` 依赖的纯 Rust 核心层
    engine.rs                 # 统一 ActionEngine: read -> diff -> backup -> apply -> audit -> rollback
    store.rs                  # SQLite WAL 存储与低内存 PRAGMA / shrink_memory
    types.rs                  # 共享 DTO、RiskLevel、39 项 ElevatedCommand 白名单
    win_util.rs               # 隐藏进程运行、OEM/UTF-8 解码、原子写盘、原生网卡/进程/注册表/内存回收
    actions/                  # 88 项强类型白名单 Action 处理器注册表
    display.rs / display_ccd.rs # CCD 多屏拓扑引擎、Win32 屏幕标识浮层、DDC/CI 与 WASAPI
    startup.rs / power.rs / ecoqos.rs / schedule.rs / timesync.rs
    services.rs / network.rs / network_extra.rs / speedtest.rs
    software.rs / software_extra.rs / hardware.rs / specs.rs
    tweaks.rs / tweaks_extra.rs / sys_repair.rs / security.rs / security_extra.rs
    toolbox.rs / profiles.rs / system_info.rs
  elevation/                  # 按需 UAC 提权通道（SDDL + 父 PID + 焚毁令牌 + 常量时间校验）
```
