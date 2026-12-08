import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { api, formatApiError, isTauriRuntime } from '../api';
import { getModuleMeta, MODULES } from '../catalog';
import type {
  ActionSpec,
  AppSettings,
  AuditEntry,
  BluetoothGuardTick,
  CpuGuardConfig,
  CpuGuardTick,
  CursorGuardTick,
  ElevationStatus,
  ExternalToolEntry,
  FavoriteItem,
  GlassTint,
  HistoryItem,
  IpGuardConfig,
  IpGuardTick,
  KeepAwakeMode,
  MemoryGuardTick,
  NativeToolId,
  RouteId,
  SystemOverview,
  UiMode,
  UpdateCheckResult,
  WindowBackdrop,
} from '../types';

export interface ToastItem {
  id: number;
  kind: 'info' | 'ok' | 'warn' | 'error';
  message: string;
}

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'system',
  glassTint: 'dusk',
  windowBackdrop: 'acrylic',
  uiMode: 'simple',
  closeToTray: true,
  destroyWebviewOnClose: true,
  elevationMode: 'window',
  elevationTtlSecs: 300,
  lanApiEnabled: false,
  lanApiPort: 17390,
  autoCheckUpdates: false,
};

const DEFAULT_ELEVATION: ElevationStatus = {
  active: false,
  isSelfElevated: false,
  mode: 'window',
  ttlSecs: 300,
  remainingSecs: 0,
  workerPid: null,
  actionsExecuted: 0,
};

class AppStore {
  readonly inTauri = isTauriRuntime();

  activeRoute = $state<RouteId>('overview');
  activeTab = $state<string | null>(null);
  tabRequestNonce = $state(0);
  paletteOpen = $state(false);
  loading = $state(false);
  busyLabel = $state<string | null>(null);

  overview = $state<SystemOverview | null>(null);
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });
  elevation = $state<ElevationStatus>({ ...DEFAULT_ELEVATION });
  actions = $state<ActionSpec[]>([]);
  audits = $state<AuditEntry[]>([]);
  favorites = $state<FavoriteItem[]>([]);
  history = $state<HistoryItem[]>([]);
  externalTools = $state<ExternalToolEntry[]>([]);
  toasts = $state<ToastItem[]>([]);
  lastUpdateCheck = $state<UpdateCheckResult | null>(null);
  updateAutoApply = $state(false);
  memTick = $state<MemoryGuardTick | null>(null);
  cpuTick = $state<CpuGuardTick | null>(null);
  cpuCfg = $state<CpuGuardConfig | null>(null);
  ipTick = $state<IpGuardTick | null>(null);
  nativeBackdropActive = $state(false);
  resolvedTheme = $state<'light' | 'dark' | 'bebop'>('dark');

  private toastSeq = 0;
  private autoUpdateCheckedOnce = false;
  private countdownTimer: ReturnType<typeof setInterval> | null = null;
  private unlistenNav: UnlistenFn | null = null;
  private unlistenMemTick: UnlistenFn | null = null;
  private unlistenCpuTick: UnlistenFn | null = null;
  private unlistenCpuCfg: UnlistenFn | null = null;
  private unlistenCursorTick: UnlistenFn | null = null;
  private unlistenBtTick: UnlistenFn | null = null;
  private unlistenIpTick: UnlistenFn | null = null;
  private unlistenIpCfg: UnlistenFn | null = null;
  private lastMemEventId = '';
  private lastIpEventId = '';
  private lastCursorEventId = '';
  private lastBtEventId = '';
  private ipNotifyToast = true;

  navigate(route: RouteId, tab: string | null = null, labelOverride?: string) {
    this.activeRoute = route;
    this.activeTab = tab;
    if (tab !== null) {
      this.tabRequestNonce += 1;
    }
    this.paletteOpen = false;
    if (this.inTauri) {
      if (route !== 'overview' || tab) {
        const meta = getModuleMeta(route);
        const lbl = labelOverride || meta.label;
        void api
          .recordHistory(route, tab, lbl)
          .then((h) => (this.history = h))
          .catch(() => {});
      }
      if (route === 'audit') {
        void this.refreshAudits();
      } else if (route === 'overview') {
        void this.refreshOverview();
      }
    }
  }

  applyDeepLink(raw: string) {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const [routePart, tabPart] = trimmed.split(':');
    const valid = MODULES.find((m) => m.id === routePart);
    if (valid) {
      this.navigate(valid.id, tabPart || null);
    }
  }

  consumeTabFor(route: RouteId): string | null {
    if (this.activeRoute === route && this.activeTab) {
      const t = this.activeTab;
      this.activeTab = null;
      return t;
    }
    return null;
  }

  isFavorite(route: RouteId, tab: string | null = null): boolean {
    const id = tab ? `${route}:${tab}` : route;
    return this.favorites.some((f) => f.id === id);
  }

  async toggleFavorite(item: { route: RouteId; tab?: string | null; label: string; desc: string }) {
    const tab = item.tab ?? null;
    const id = tab ? `${item.route}:${tab}` : item.route;
    const exists = this.favorites.some((f) => f.id === id);
    const next = exists
      ? this.favorites.filter((f) => f.id !== id)
      : [...this.favorites, { id, route: item.route, tab, label: item.label, desc: item.desc }];
    this.favorites = next;
    if (this.inTauri) {
      try {
        this.favorites = await api.saveFavorites(next);
      } catch (err) {
        this.pushToast('error', `保存收藏失败：${formatApiError(err)}`);
        return;
      }
    }
    this.pushToast('info', exists ? `已取消收藏「${item.label}」` : `已收藏「${item.label}」到首页常用`);
  }

  async moveFavorite(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= this.favorites.length) return;
    const copy = [...this.favorites];
    const [moved] = copy.splice(index, 1);
    copy.splice(target, 0, moved);
    this.favorites = copy;
    if (this.inTauri) {
      try {
        this.favorites = await api.saveFavorites(copy);
      } catch {
        // ignore
      }
    }
  }

  async refreshExternalTools() {
    if (!this.inTauri) return;
    try {
      this.externalTools = await api.listExternalTools();
    } catch {
      // ignore
    }
  }

  async launchExternalTool(id: string, forceAdmin?: boolean) {
    if (!this.inTauri) return;
    try {
      const name = await api.launchExternalTool(id, forceAdmin);
      this.pushToast('ok', `已启动：${name}`);
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    }
  }

  async createDesktopShortcut(route: RouteId, tab?: string | null, labelOverride?: string) {
    if (!this.inTauri) return;
    const meta = getModuleMeta(route);
    const label = labelOverride || meta.label;
    const target = tab ? `${route}:${tab}` : route;
    try {
      await api.createDesktopShortcut(
        `WinDeck - ${label}`,
        target,
        `直达 WinDeck「${label}」`,
      );
      this.pushToast('ok', `已在桌面创建快捷方式「WinDeck - ${label}」`);
    } catch (err) {
      this.pushToast('error', `创建快捷方式失败：${formatApiError(err)}`);
    }
  }

  pushToast(kind: ToastItem['kind'], message: string) {
    const id = ++this.toastSeq;
    this.toasts = [...this.toasts, { id, kind, message }];
    setTimeout(() => {
      this.toasts = this.toasts.filter((t) => t.id !== id);
    }, 3800);
  }

  applyTheme(
    theme: AppSettings['theme'],
    glassTint: GlassTint = this.settings.glassTint ?? 'dusk',
    windowBackdrop: WindowBackdrop = this.settings.windowBackdrop ?? 'acrylic',
  ) {
    if (typeof document === 'undefined') return;
    const prefersDark =
      typeof window !== 'undefined' &&
      window.matchMedia('(prefers-color-scheme: dark)').matches;
    const resolved: 'light' | 'dark' | 'bebop' =
      theme === 'system' ? (prefersDark ? 'dark' : 'light') : theme;
    this.resolvedTheme = resolved;
    const el = document.documentElement;
    el.setAttribute('data-theme', resolved);
    el.setAttribute('data-glass-tint', glassTint);
    el.setAttribute('data-backdrop', resolved === 'bebop' ? 'solid' : windowBackdrop);
    el.setAttribute(
      'data-backdrop-native',
      this.nativeBackdropActive && resolved !== 'bebop' && windowBackdrop !== 'solid' ? '1' : '0',
    );
    try {
      if (theme === 'system') {
        window.localStorage.removeItem('windeck_theme');
      } else {
        window.localStorage.setItem('windeck_theme', theme);
      }
      window.localStorage.setItem('windeck_glass_tint', glassTint);
      window.localStorage.setItem('windeck_backdrop', windowBackdrop);
    } catch {
      // Ignore storage failures
    }
  }

  async init() {
    this.applyTheme(this.settings.theme, this.settings.glassTint, this.settings.windowBackdrop);
    if (!this.inTauri) return;
    this.loading = true;
    try {
      // Lean startup: skip eager 80-row audit JSON & unused action catalog until needed.
      const [settings, overview, elevation, favorites, history, externalTools, pending, nativeBg] =
        await Promise.all([
          api.getSettings(),
          api.getOverview(),
          api.getElevationStatus(),
          api.listFavorites(),
          api.listHistory(),
          api.listExternalTools(),
          api.takePendingOpenRoute(),
          api.getNativeBackdropActive().catch(() => false),
        ]);
      this.settings = {
        ...DEFAULT_SETTINGS,
        ...settings,
      };
      this.nativeBackdropActive = Boolean(nativeBg);
      this.applyTheme(
        this.settings.theme,
        this.settings.glassTint,
        this.settings.windowBackdrop,
      );
      this.overview = overview;
      this.elevation = elevation;
      this.favorites = favorites;
      this.history = history;
      this.externalTools = externalTools;
      this.syncCountdownTimer();
      if (pending) {
        this.applyDeepLink(pending);
      }
      this.unlistenNav = await listen<string>('windeck://navigate', (event) => {
        if (event.payload) this.applyDeepLink(event.payload);
      });
      if (this.unlistenMemTick) {
        this.unlistenMemTick();
      }
      this.unlistenMemTick = await listen<MemoryGuardTick>('windeck://mem-tick', (event) => {
        const tick = event.payload;
        if (!tick) return;
        this.memTick = tick;
        if (tick.newEvent && tick.newEvent.id !== this.lastMemEventId) {
          this.lastMemEventId = tick.newEvent.id;
          if (tick.newEvent.actualMode === 'skipped') {
            this.pushToast('warn', `内存自动守护：${tick.newEvent.note}`);
          } else {
            const freedMb = Math.round(tick.newEvent.freedBytes / (1024 * 1024));
            this.pushToast(
              'ok',
              `内存自动释放：${tick.newEvent.triggerLoadPercent}% → ${tick.newEvent.afterLoadPercent}%（回落约 ${freedMb} MB）`,
            );
          }
        }
      });
      void api
        .getMemoryGuardStatus()
        .then((st) => {
          if (st.config.monitorEnabled) {
            this.memTick = {
              running: st.running,
              monitorEnabled: st.config.monitorEnabled,
              autoReleaseEnabled: st.config.autoReleaseEnabled,
              thresholdPercent: st.config.thresholdPercent,
              showTopbarPill: st.config.showTopbarPill,
              showTrayPercent: st.config.showTrayPercent,
              canSilentDeepRelease: st.canSilentDeepRelease,
              isSelfElevated: st.isSelfElevated,
              current: st.current,
              aboveThresholdSecs: st.aboveThresholdSecs,
              cooldownRemainingSecs: st.cooldownRemainingSecs,
              totalAutoReleases: st.totalAutoReleases,
              totalFreedBytes: st.totalFreedBytes,
              newEvent: null,
            };
          }
        })
        .catch(() => {});
      if (this.unlistenIpTick) {
        this.unlistenIpTick();
      }
      this.unlistenIpTick = await listen<IpGuardTick>('windeck://ip-tick', (event) => {
        const tick = event.payload;
        if (!tick) return;
        this.ipTick = tick;
        if (this.ipNotifyToast && tick.newEvents && tick.newEvents.length > 0) {
          for (const ev of tick.newEvents) {
            if (!ev.oldIp || ev.id === this.lastIpEventId) continue;
            this.lastIpEventId = ev.id;
            const kind =
              ev.kind === 'cn'
                ? '国内直连 IP'
                : ev.kind === 'public'
                  ? '海外/代理 IP'
                  : '局域网 IP';
            const loc = ev.newLocation ? `（${ev.newLocation}）` : '';
            this.pushToast(
              ev.expectedMismatch ? 'error' : 'warn',
              `${kind}已变更：${ev.oldIp} → ${ev.newIp}${loc}`,
            );
          }
        }
      });
      if (this.unlistenIpCfg) {
        this.unlistenIpCfg();
      }
      this.unlistenIpCfg = await listen<IpGuardConfig>('windeck://ip-config', (event) => {
        if (event.payload) this.ipNotifyToast = event.payload.notifyToast;
      });
      void api
        .getIpGuardStatus()
        .then((st) => {
          this.ipNotifyToast = st.config.notifyToast;
          this.ipTick = {
            running: st.running,
            nextCheckInSecs: st.nextCheckInSecs,
            snapshot: st.snapshot,
            totalChanges: st.totalChanges,
            newEvents: [],
          };
        })
        .catch(() => {});
      if (this.unlistenCpuTick) {
        this.unlistenCpuTick();
      }
      this.unlistenCpuTick = await listen<CpuGuardTick>('windeck://cpu-tick', (event) => {
        if (event.payload) this.cpuTick = event.payload;
      });
      if (this.unlistenCpuCfg) {
        this.unlistenCpuCfg();
      }
      this.unlistenCpuCfg = await listen<CpuGuardConfig>('windeck://cpu-config', (event) => {
        if (event.payload) this.cpuCfg = event.payload;
      });
      if (this.unlistenCursorTick) {
        this.unlistenCursorTick();
      }
      this.unlistenCursorTick = await listen<CursorGuardTick>('windeck://cursor-tick', (event) => {
        const ev = event.payload?.newEvent;
        if (ev && ev.id !== this.lastCursorEventId) {
          this.lastCursorEventId = ev.id;
          if (ev.kind === 'hotkey_unlocked' || ev.kind === 'tray_unlocked' || ev.kind === 'auto_unlocked') {
            this.pushToast(ev.unlocked ? 'ok' : 'warn', ev.summary);
          } else if (ev.kind === 'detected') {
            this.pushToast('warn', ev.summary);
          }
        }
      });
      if (this.unlistenBtTick) {
        this.unlistenBtTick();
      }
      this.unlistenBtTick = await listen<BluetoothGuardTick>('windeck://bt-tick', (event) => {
        const list = event.payload?.newEvents ?? [];
        const newest = list[0];
        if (newest && newest.id !== this.lastBtEventId) {
          this.lastBtEventId = newest.id;
          this.pushToast('warn', newest.summary);
        }
      });
      void api
        .getCpuGuardStatus()
        .then((st) => {
          this.cpuCfg = st.config;
          if (st.running || st.samples.length > 0) {
            this.cpuTick = {
              running: st.running,
              engaged: st.engaged,
              aboveSustainSecs: st.aboveSustainSecs,
              activeThrottledPids: st.activeThrottledPids,
              skippedElevatedPids: st.skippedElevatedPids,
              activeGroups: st.activeGroups,
              totalInterventions: st.totalInterventions,
              current: st.current,
              newEvent: null,
            };
          }
        })
        .catch(() => {});
      if (settings.autoCheckUpdates && !this.autoUpdateCheckedOnce && !this.lastUpdateCheck) {
        this.autoUpdateCheckedOnce = true;
        setTimeout(() => {
          void this.runSilentUpdateCheck();
        }, 2200);
      }
    } catch (err) {
      this.pushToast('error', `初始化失败：${formatApiError(err)}`);
    } finally {
      this.loading = false;
    }
  }

  private syncCountdownTimer() {
    if (this.countdownTimer) {
      clearInterval(this.countdownTimer);
      this.countdownTimer = null;
    }
    if (this.elevation.active && !this.elevation.isSelfElevated) {
      this.countdownTimer = setInterval(() => {
        if (this.elevation.remainingSecs <= 1) {
          void this.refreshElevation();
        } else {
          this.elevation = {
            ...this.elevation,
            remainingSecs: this.elevation.remainingSecs - 1,
          };
        }
      }, 1000);
    }
  }

  dismissToast(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  private async runSilentUpdateCheck() {
    if (!this.inTauri || !this.settings.autoCheckUpdates) return;
    try {
      const res = await api.checkAppUpdate();
      this.lastUpdateCheck = res;
      if (res.hasUpdate) {
        this.pushToast('info', `发现 WinDeck 新版本 ${res.latestTag}，前往「软件设置」可一键更新重启`);
      }
    } catch {
      // Quietly ignore transient network/offline failures during optional startup check.
    }
  }

  async refreshOverview(force = false) {
    if (!this.inTauri) return;
    try {
      this.overview = await api.getOverview(force);
    } catch (err) {
      this.pushToast('error', `刷新状态失败：${formatApiError(err)}`);
    }
  }

  async refreshElevation() {
    if (!this.inTauri) return;
    try {
      this.elevation = await api.getElevationStatus();
      this.syncCountdownTimer();
    } catch {
      // ignore transient errors
    }
  }

  async refreshAudits(moduleFilter?: string, query?: string) {
    if (!this.inTauri) return;
    try {
      this.audits = await api.listAudits({ limit: 120, moduleFilter, query });
    } catch (err) {
      this.pushToast('error', `加载审计日志失败：${formatApiError(err)}`);
    }
  }

  async saveSettings(next: AppSettings, silent = false) {
    const normalized: AppSettings = { ...DEFAULT_SETTINGS, ...next };
    this.settings = normalized;
    this.applyTheme(normalized.theme, normalized.glassTint, normalized.windowBackdrop);
    if (!this.inTauri) return;
    try {
      const saved = await api.saveSettings(normalized);
      const nativeBg = await api.getNativeBackdropActive().catch(() => this.nativeBackdropActive);
      this.settings = { ...DEFAULT_SETTINGS, ...saved };
      this.nativeBackdropActive = Boolean(nativeBg);
      this.applyTheme(
        this.settings.theme,
        this.settings.glassTint,
        this.settings.windowBackdrop,
      );
      await this.refreshElevation();
      if (!silent) this.pushToast('ok', '设置已保存');
    } catch (err) {
      this.pushToast('error', `保存设置失败：${formatApiError(err)}`);
    }
  }

  async setGlassTint(glassTint: GlassTint) {
    if (this.settings.glassTint === glassTint) return;
    const labels: Record<GlassTint, string> = {
      dusk: '深空暮蓝',
      titanium: '烟熏钛金',
      warm: '暖夜曜石',
    };
    await this.saveSettings({ ...this.settings, glassTint }, true);
    this.pushToast('info', `暗玻璃底光已切换为：${labels[glassTint]}`);
  }

  async setWindowBackdrop(windowBackdrop: WindowBackdrop) {
    if (this.settings.windowBackdrop === windowBackdrop) return;
    const labels: Record<WindowBackdrop, string> = {
      acrylic: 'Win11 原生 Acrylic 液态玻璃',
      mica: 'Win11 原生 Mica 云母',
      solid: '纯色氛围渐变（不透底）',
    };
    await this.saveSettings({ ...this.settings, windowBackdrop }, true);
    this.pushToast('info', `窗口透底已切换为：${labels[windowBackdrop]}`);
  }

  async setUiMode(mode: UiMode) {
    if (this.settings.uiMode === mode) return;
    await this.saveSettings({ ...this.settings, uiMode: mode }, true);
    this.pushToast('info', mode === 'simple' ? '已切换为「简单模式」（只看大白话与常用开关）' : '已切换为「专业模式」（显示完整路径与高级参数）');
  }

  async cycleTheme() {
    const order: AppSettings['theme'][] = ['system', 'light', 'dark', 'bebop'];
    const next = order[(order.indexOf(this.settings.theme) + 1) % order.length];
    const labels: Record<AppSettings['theme'], string> = {
      system: '跟随系统',
      light: '浅色',
      dark: '深色',
      bebop: '星际牛仔 · Hi-Fi 暗房',
    };
    await this.saveSettings({ ...this.settings, theme: next }, true);
    this.pushToast('info', `外观已切换为：${labels[next]}`);
  }

  async setKeepAwake(mode: KeepAwakeMode) {
    if (!this.inTauri) {
      this.pushToast('warn', '请在 Tauri 桌面端中执行系统操作');
      return;
    }
    this.busyLabel = '正在更新防休眠状态…';
    try {
      const res = await api.executeAction('power.keep_awake.set', { mode });
      await Promise.all([this.refreshOverview(), this.refreshAudits()]);
      this.pushToast(res.status === 'noop' ? 'info' : 'ok', res.message);
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    } finally {
      this.busyLabel = null;
    }
  }

  async runSandboxNote(note: string) {
    if (!this.inTauri) return;
    this.busyLabel = '正在写入沙盒快照…';
    try {
      const res = await api.executeAction('audit.sandbox_note.set', { note });
      await Promise.all([this.refreshOverview(), this.refreshAudits()]);
      this.pushToast(res.status === 'noop' ? 'info' : 'ok', `沙盒演练：${res.message}`);
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    } finally {
      this.busyLabel = null;
    }
  }

  async pingElevation() {
    if (!this.inTauri) {
      this.pushToast('warn', '请在 Tauri 桌面端中测试 UAC 提权通道');
      return;
    }
    this.busyLabel = '等待 UAC 授权 / 提权通道握手…';
    try {
      const res = await api.executeAction('system.elevation.ping', {});
      await Promise.all([this.refreshElevation(), this.refreshAudits(), this.refreshOverview()]);
      this.pushToast('ok', res.message);
    } catch (err) {
      await Promise.all([this.refreshElevation(), this.refreshAudits()]);
      this.pushToast('warn', formatApiError(err));
    } finally {
      this.busyLabel = null;
    }
  }

  async unlockElevation() {
    if (!this.inTauri) return;
    this.busyLabel = '等待 UAC 授权…';
    try {
      this.elevation = await api.unlockElevation();
      this.syncCountdownTimer();
      this.pushToast('ok', `管理员授权窗已开启（PID ${this.elevation.workerPid ?? '-'}）`);
    } catch (err) {
      this.pushToast('warn', formatApiError(err));
    } finally {
      this.busyLabel = null;
    }
  }

  async lockElevation() {
    if (!this.inTauri) return;
    try {
      this.elevation = await api.lockElevation();
      this.syncCountdownTimer();
      this.pushToast('info', '已锁定并退出提权 Worker');
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    }
  }

  async rollback(auditId: string) {
    if (!this.inTauri) return;
    this.busyLabel = '正在从快照回滚…';
    try {
      const res = await api.rollbackAudit(auditId);
      await Promise.all([this.refreshOverview(), this.refreshAudits()]);
      this.pushToast('ok', res.message);
    } catch (err) {
      this.pushToast('error', `回滚失败：${formatApiError(err)}`);
    } finally {
      this.busyLabel = null;
    }
  }

  async openNativeTool(tool: NativeToolId, label?: string) {
    if (!this.inTauri) {
      this.pushToast('warn', '仅支持在桌面端启动 Windows 原生工具');
      return;
    }
    try {
      await api.openNativeTool(tool);
      if (label) this.pushToast('info', `已启动：${label}`);
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    }
  }

  async unlockCursorNow() {
    if (!this.inTauri) {
      this.pushToast('warn', '仅支持在桌面端解除鼠标锁定');
      return;
    }
    try {
      const res = await api.unlockCursorNow();
      this.pushToast(res.stillClipped ? 'warn' : res.wasClipped ? 'ok' : 'info', res.message);
    } catch (err) {
      this.pushToast('error', formatApiError(err));
    }
  }

  async minimizeToTrayOnly() {
    if (!this.inTauri) return;
    await api.minimizeToTrayOnly();
  }

  async quitApp() {
    if (!this.inTauri) return;
    await api.quitApp();
  }

  destroy() {
    if (this.countdownTimer) {
      clearInterval(this.countdownTimer);
      this.countdownTimer = null;
    }
    if (this.unlistenNav) {
      this.unlistenNav();
      this.unlistenNav = null;
    }
    if (this.unlistenMemTick) {
      this.unlistenMemTick();
      this.unlistenMemTick = null;
    }
    if (this.unlistenCpuTick) {
      this.unlistenCpuTick();
      this.unlistenCpuTick = null;
    }
    if (this.unlistenCpuCfg) {
      this.unlistenCpuCfg();
      this.unlistenCpuCfg = null;
    }
    if (this.unlistenCursorTick) {
      this.unlistenCursorTick();
      this.unlistenCursorTick = null;
    }
    if (this.unlistenBtTick) {
      this.unlistenBtTick();
      this.unlistenBtTick = null;
    }
    if (this.unlistenIpTick) {
      this.unlistenIpTick();
      this.unlistenIpTick = null;
    }
    if (this.unlistenIpCfg) {
      this.unlistenIpCfg();
      this.unlistenIpCfg = null;
    }
  }
}

export const appStore = new AppStore();
