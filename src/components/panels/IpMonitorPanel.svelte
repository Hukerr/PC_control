<script lang="ts">
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    AlertTriangle,
    Bell,
    CheckCircle2,
    CircleDot,
    Clock,
    Copy,
    Eye,
    EyeOff,
    Globe,
    Info,
    Network,
    RefreshCw,
    ShieldCheck,
    Trash2,
    Volume2,
    WifiOff,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { formatTimestamp, formatUptime } from '../../lib/format';
  import { appStore } from '../../lib/stores/app.svelte';
  import type {
    FloatBallConfig,
    FloatBallStatus,
    IpChangeEvent,
    IpGuardConfig,
    IpGuardStatus,
  } from '../../lib/types';

  let { isSimple = true }: { isSimple?: boolean } = $props();

  let status = $state<IpGuardStatus | null>(null);
  let fbStatus = $state<FloatBallStatus | null>(null);
  let saving = $state(false);
  let checking = $state(false);
  let fbBusy = $state(false);
  let filterKind = $state<'all' | 'public' | 'lan'>('all');
  let expectedDraft = $state('');
  let countdownSecs = $state(0);

  let unlistenIpCfg: UnlistenFn | null = null;
  let unlistenFbCfg: UnlistenFn | null = null;
  let countdownTimer: ReturnType<typeof setInterval> | null = null;
  let lastSyncedTickKey = '';

  let cfg = $derived(status?.config ?? null);
  let snap = $derived(status?.snapshot ?? null);
  let events = $derived(status?.events ?? []);
  let filteredEvents = $derived(
    filterKind === 'all' ? events : events.filter((e) => e.kind === filterKind),
  );

  function maskIp(ip: string | null | undefined, shouldMask: boolean): string {
    if (!ip) return '—';
    if (!shouldMask) return ip;
    const t = ip.trim();
    const v4 = t.split('.');
    if (v4.length === 4) return `${v4[0]}.${v4[1]}.*.${v4[3]}`;
    if (t.includes(':')) {
      const segs = t.split(':').filter(Boolean);
      if (segs.length >= 3) return `${segs[0]}:${segs[1]}:*:${segs[segs.length - 1]}`;
    }
    return t;
  }

  async function copyIp(ip: string | null | undefined, label: string) {
    if (!ip) return;
    try {
      await navigator.clipboard.writeText(ip);
      appStore.pushToast('info', `已复制${label}：${cfg?.maskIpInUi ? maskIp(ip, true) : ip}`);
    } catch {
      appStore.pushToast('warn', '复制失败');
    }
  }

  async function loadAll() {
    if (!appStore.inTauri) return;
    try {
      const [ig, fb] = await Promise.all([api.getIpGuardStatus(), api.getFloatBallStatus()]);
      status = ig;
      fbStatus = fb;
      expectedDraft = ig.config.expectedPublicIp;
      countdownSecs = ig.nextCheckInSecs;
      if (ig.snapshot.unreadChanges > 0) {
        void api.ackIpGuardUnread();
        status = { ...ig, snapshot: { ...ig.snapshot, unreadChanges: 0 } };
        if (appStore.ipTick) {
          appStore.ipTick = {
            ...appStore.ipTick,
            snapshot: { ...appStore.ipTick.snapshot, unreadChanges: 0 },
          };
        }
      }
    } catch (err) {
      appStore.pushToast('error', `读取 IP 监控状态失败：${formatApiError(err)}`);
    }
  }

  async function patchConfig(patch: Partial<IpGuardConfig>, toastMsg?: string) {
    if (!cfg || saving || !appStore.inTauri) return;
    saving = true;
    try {
      const next: IpGuardConfig = { ...cfg, ...patch };
      const saved = await api.saveIpGuardConfig(next);
      status = saved;
      expectedDraft = saved.config.expectedPublicIp;
      countdownSecs = saved.nextCheckInSecs;
      if (toastMsg) appStore.pushToast('ok', toastMsg);
    } catch (err) {
      appStore.pushToast('error', `保存 IP 监控配置失败：${formatApiError(err)}`);
    } finally {
      saving = false;
    }
  }

  async function runCheckNow() {
    if (checking || !appStore.inTauri) return;
    checking = true;
    try {
      const updated = await api.checkIpNow();
      status = updated;
      countdownSecs = updated.nextCheckInSecs;
      if (updated.snapshot.online) {
        const shown = updated.snapshot.publicIp
          ? maskIp(updated.snapshot.publicIp, updated.config.maskIpInUi)
          : '—';
        appStore.pushToast(
          updated.snapshot.expectedMismatch ? 'warn' : 'ok',
          updated.snapshot.expectedMismatch
            ? `检测完成：当前公网 IP ${shown}（偏离预期基准）`
            : `检测完成：当前公网 IP ${shown}`,
        );
      } else {
        appStore.pushToast('warn', updated.snapshot.lastError ?? '公网 IP 检测失败（请检查网络或代理）');
      }
    } catch (err) {
      appStore.pushToast('error', `检测 IP 失败：${formatApiError(err)}`);
    } finally {
      checking = false;
    }
  }

  async function toggleBallIp() {
    if (!fbStatus || fbBusy || !appStore.inTauri) return;
    fbBusy = true;
    try {
      const cur = fbStatus.config;
      // Turning on while floating ball is hidden enables both so user sees it right away.
      const next: FloatBallConfig = cur.enabled
        ? { ...cur, showIp: !cur.showIp }
        : { ...cur, enabled: true, showIp: true };
      fbStatus = await api.saveFloatBallConfig(next);
      appStore.pushToast(
        'ok',
        next.showIp ? '已在桌面悬浮球开启实时 IP 显示' : '已隐藏悬浮球 IP 栏',
      );
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      fbBusy = false;
    }
  }

  async function saveExpectedIp(val: string) {
    const t = val.trim();
    if (t && !/^(\d{1,3}\.){3}\d{1,3}$/.test(t) && !t.includes(':')) {
      appStore.pushToast('warn', '请输入合法的 IPv4 或 IPv6 地址，或留空清除');
      return;
    }
    await patchConfig(
      { expectedPublicIp: t },
      t ? `已设置预期公网 IP 基准：${cfg?.maskIpInUi ? maskIp(t, true) : t}` : '已清除预期 IP 基准',
    );
  }

  async function clearHistory() {
    if (!appStore.inTauri || events.length === 0) return;
    try {
      await api.clearIpGuardEvents();
      if (status) {
        status = {
          ...status,
          events: [],
          snapshot: { ...status.snapshot, unreadChanges: 0 },
        };
      }
      appStore.pushToast('ok', '已清空 IP 变更历史记录');
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    }
  }

  async function copyHistoryText() {
    if (filteredEvents.length === 0) return;
    const masked = cfg?.maskIpInUi ?? false;
    const lines = filteredEvents.map((e: IpChangeEvent) => {
      const kind = e.kind === 'public' ? '公网' : '局域网';
      const oldStr = e.oldIp ? maskIp(e.oldIp, masked) : '首次记录';
      const newStr = maskIp(e.newIp, masked);
      const loc = e.newLocation ? ` (${e.newLocation})` : '';
      return `[${formatTimestamp(e.timestamp)}] [${kind}] ${oldStr} -> ${newStr}${loc} · ${e.note}`;
    });
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      appStore.pushToast('ok', `已复制 ${lines.length} 条 IP 变更记录到剪贴板`);
    } catch {
      appStore.pushToast('warn', '复制历史记录失败');
    }
  }

  // Sync live updates pushed by Rust `windeck://ip-tick`.
  $effect(() => {
    const tick = appStore.ipTick;
    if (!tick || !status) return;
    const key = `${tick.snapshot.lastCheckedAt ?? ''}-${tick.totalChanges}-${tick.newEvents.length}`;
    if (key === lastSyncedTickKey) return;
    lastSyncedTickKey = key;
    const mergedEvents =
      tick.newEvents.length > 0
        ? [
            ...tick.newEvents.filter((ne) => !status!.events.some((ex) => ex.id === ne.id)),
            ...status.events,
          ].slice(0, 100)
        : status.events;
    status = {
      ...status,
      running: tick.running,
      nextCheckInSecs: tick.nextCheckInSecs,
      totalChanges: tick.totalChanges,
      snapshot: { ...tick.snapshot, unreadChanges: 0 },
      events: mergedEvents,
    };
    countdownSecs = tick.nextCheckInSecs;
    if (tick.snapshot.unreadChanges > 0 && appStore.inTauri) {
      void api.ackIpGuardUnread();
    }
  });

  onMount(async () => {
    await loadAll();
    countdownTimer = setInterval(() => {
      if (status?.running && countdownSecs > 0) {
        countdownSecs -= 1;
      }
    }, 1000);
    if (appStore.inTauri) {
      try {
        unlistenIpCfg = await listen<IpGuardConfig>('windeck://ip-config', (ev) => {
          if (status) {
            status = { ...status, config: ev.payload, running: ev.payload.enabled };
            expectedDraft = ev.payload.expectedPublicIp;
          }
        });
        unlistenFbCfg = await listen<FloatBallConfig>('windeck://float-ball-config', (ev) => {
          if (fbStatus) {
            fbStatus = { ...fbStatus, config: ev.payload, running: ev.payload.enabled };
          }
        });
      } catch {
        // Ignore in browser preview
      }
    }
  });

  onDestroy(() => {
    if (countdownTimer !== null) clearInterval(countdownTimer);
    unlistenIpCfg?.();
    unlistenFbCfg?.();
  });

  const intervalOptions = [
    { secs: 15, label: '15s' },
    { secs: 30, label: '30s' },
    { secs: 60, label: '1 分钟' },
    { secs: 180, label: '3 分钟' },
    { secs: 300, label: '5 分钟' },
    { secs: 600, label: '10 分钟' },
  ];
</script>

<div class="space-y-4">
  <!-- 1. Live Status & Primary Controls -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="space-y-0.5">
        <div class="flex flex-wrap items-center gap-2">
          <Globe size={16} class="text-accent" />
          <h3 class="text-[14.5px] font-semibold text-ink">IP 实时状态与变更监控</h3>
          {#if status?.running}
            <span class="inline-flex items-center gap-1 rounded-full bg-ok/15 px-2 py-0.5 text-[10.5px] font-medium text-ok">
              <span class="h-1.5 w-1.5 rounded-full bg-ok animate-pulse"></span>
              守护中 · {countdownSecs}s 后复检
            </span>
          {:else}
            <span class="rounded-full bg-surface px-2 py-0.5 text-[10.5px] text-ink-subtle ring-1 ring-border">
              已暂停（零外网请求）
            </span>
          {/if}
          {#if snap && !snap.online}
            <span class="inline-flex items-center gap-1 rounded-full bg-danger/15 px-2 py-0.5 text-[10.5px] font-medium text-danger">
              <WifiOff size={11} /> 离线 / 超时（连续 {snap.consecutiveFailures} 次）
            </span>
          {/if}
          {#if snap?.expectedMismatch}
            <span class="inline-flex items-center gap-1 rounded-full bg-danger/15 px-2 py-0.5 text-[10.5px] font-medium text-danger">
              <AlertTriangle size={11} /> 偏离预期 IP
            </span>
          {/if}
        </div>
        <p class="text-[12px] text-ink-subtle">
          自动跟随 Windows 系统代理与 VPN / TUN 路由；检测到公网出口或局域网 IP 真实变化时立即提醒并记录历史（断网瞬间不误报）。
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          disabled={!cfg || saving}
          onclick={() => void patchConfig({ maskIpInUi: !cfg?.maskIpInUi })}
          title={cfg?.maskIpInUi ? '显示完整 IP' : '隐藏中间段以防截图泄露'}
          class="flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          {#if cfg?.maskIpInUi}
            <EyeOff size={13} />
            <span>已打码</span>
          {:else}
            <Eye size={13} />
            <span>打码</span>
          {/if}
        </button>

        <button
          type="button"
          disabled={!fbStatus || fbBusy}
          onclick={() => void toggleBallIp()}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {fbStatus?.config.enabled && fbStatus?.config.showIp
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted hover:text-ink'}"
          title="在桌面原生毛玻璃悬浮球中实时显示当前 IP"
        >
          <CircleDot size={13} />
          <span>
            {fbStatus?.config.enabled && fbStatus?.config.showIp ? '悬浮球已显 IP' : '悬浮球显示 IP'}
          </span>
        </button>

        <button
          type="button"
          disabled={checking || !appStore.inTauri}
          onclick={() => void runCheckNow()}
          class="flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-white hover:opacity-90 disabled:opacity-50 cursor-pointer"
        >
          <RefreshCw size={13} class={checking ? 'animate-spin' : ''} />
          <span>{checking ? '检测中…' : '立即检测一次'}</span>
        </button>

        <button
          type="button"
          role="switch"
          aria-checked={cfg?.enabled ?? false}
          disabled={!cfg || saving}
          onclick={() =>
            void patchConfig(
              { enabled: !(cfg?.enabled ?? false) },
              cfg?.enabled ? '已暂停后台 IP 监控' : '已开启后台持续 IP 监控',
            )}
          class="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors disabled:opacity-50 cursor-pointer {cfg?.enabled
            ? 'bg-accent'
            : 'bg-border-strong'}"
          title={cfg?.enabled ? '关闭后台 IP 监控' : '开启后台 IP 监控'}
        >
          <span
            class="inline-block h-4.5 w-4.5 rounded-full bg-white shadow-xs transition-transform {cfg?.enabled
              ? 'translate-x-[22px]'
              : 'translate-x-[3px]'}"
          ></span>
        </button>
      </div>
    </div>

    <!-- 3 Hero KPI Cards -->
    <div class="grid gap-3 md:grid-cols-3">
      <!-- Public IP -->
      <div
        class="rounded-xl border p-3.5 space-y-1.5 {snap?.expectedMismatch
          ? 'border-danger/50 bg-danger/8'
          : 'border-border bg-surface/65'}"
      >
        <div class="flex items-center justify-between text-[11.5px] text-ink-subtle">
          <span class="flex items-center gap-1.5">
            <Globe size={12.5} class="text-accent" />
            <span>公网出口 IP</span>
            {#if snap?.publicCountry}
              <span class="rounded bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] font-semibold text-accent">
                {snap.publicCountry}
              </span>
            {/if}
          </span>
          {#if snap?.publicIp}
            <button
              type="button"
              onclick={() => void copyIp(snap?.publicIp, '公网 IP')}
              class="rounded p-1 text-ink-subtle hover:bg-panel hover:text-ink cursor-pointer"
              title="复制完整公网 IP"
            >
              <Copy size={12} />
            </button>
          {/if}
        </div>
        <div class="truncate font-mono text-[18px] font-bold tracking-tight tabular-nums {snap?.expectedMismatch ? 'text-danger' : 'text-ink'}">
          {snap?.publicIp ? maskIp(snap.publicIp, cfg?.maskIpInUi ?? false) : '尚未检测'}
        </div>
        <div class="truncate text-[11.5px] text-ink-muted">
          {#if snap?.publicLocation}
            {snap.publicLocation}
          {:else if snap?.publicIp}
            已记录公网地址
          {:else}
            点击「立即检测一次」或打开监控开关
          {/if}
        </div>
        {#if !isSimple && (snap?.publicSource || snap?.publicSince)}
          <div class="truncate font-mono text-[10.5px] text-ink-subtle">
            {#if snap.publicSource}源：{snap.publicSource}{/if}
            {#if snap.publicSince} · 始于 {formatTimestamp(snap.publicSince)}{/if}
          </div>
        {/if}
      </div>

      <!-- LAN IP -->
      <div class="rounded-xl border border-border bg-surface/65 p-3.5 space-y-1.5">
        <div class="flex items-center justify-between text-[11.5px] text-ink-subtle">
          <span class="flex items-center gap-1.5">
            <Network size={12.5} class="text-ok" />
            <span>本机局域网 / 路由 IPv4</span>
            {#if snap?.lanIsTun}
              <span class="rounded bg-warn/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-warn">
                TUN
              </span>
            {/if}
          </span>
          {#if snap?.lanIp}
            <button
              type="button"
              onclick={() => void copyIp(snap?.lanIp, '局域网 IP')}
              class="rounded p-1 text-ink-subtle hover:bg-panel hover:text-ink cursor-pointer"
              title="复制局域网 IP"
            >
              <Copy size={12} />
            </button>
          {/if}
        </div>
        <div class="truncate font-mono text-[18px] font-bold tracking-tight tabular-nums text-ink">
          {snap?.lanIp ? maskIp(snap.lanIp, cfg?.maskIpInUi ?? false) : '未连接'}
        </div>
        <div class="truncate text-[11.5px] text-ink-muted">
          {snap?.lanIsTun
            ? '当前默认路由经由虚拟网卡 / TUN 代理'
            : '本地纯路由探测（零外网发包）'}
        </div>
        {#if !isSimple && snap?.lanSince}
          <div class="truncate font-mono text-[10.5px] text-ink-subtle">
            始于 {formatTimestamp(snap.lanSince)}
          </div>
        {/if}
      </div>

      <!-- Change counter & last check -->
      <div class="rounded-xl border border-border bg-surface/65 p-3.5 space-y-1.5">
        <div class="flex items-center justify-between text-[11.5px] text-ink-subtle">
          <span class="flex items-center gap-1.5">
            <Clock size={12.5} />
            <span>累计变更 / 上次检测</span>
          </span>
          {#if snap?.online && snap?.lastCheckedAt}
            <CheckCircle2 size={13} class="text-ok" />
          {/if}
        </div>
        <div class="flex items-baseline gap-2">
          <span class="font-mono text-[18px] font-bold tabular-nums text-ink">
            {status?.totalChanges ?? 0}
          </span>
          <span class="text-[12px] text-ink-subtle">次真实变更</span>
        </div>
        <div class="truncate text-[11.5px] text-ink-muted font-mono tabular-nums">
          {snap?.lastCheckedAt ? `上次：${formatTimestamp(snap.lastCheckedAt)}` : '本次启动尚未执行检测'}
        </div>
        {#if snap?.lastError}
          <div class="truncate text-[10.5px] text-danger" title={snap.lastError}>
            {snap.lastError}
          </div>
        {/if}
      </div>
    </div>
  </section>

  <!-- 2. Monitor Rules & Notification Settings -->
  {#if cfg}
    <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
      <div class="flex items-center gap-2">
        <ShieldCheck size={15.5} class="text-accent" />
        <h3 class="text-[14px] font-semibold text-ink">监控规则与变更提醒</h3>
      </div>

      <div class="grid gap-4 border-t border-border pt-3.5 md:grid-cols-2">
        <!-- Interval -->
        <div class="space-y-1.5">
          <div class="text-[12px] font-medium text-ink-muted">检测间隔</div>
          <div class="flex flex-wrap gap-1.5">
            {#each intervalOptions as opt}
              <button
                type="button"
                disabled={saving}
                onclick={() => void patchConfig({ intervalSecs: opt.secs })}
                class="rounded-lg border px-2.5 py-1 font-mono text-[11.5px] cursor-pointer {cfg.intervalSecs === opt.secs
                  ? 'border-accent bg-accent-soft font-semibold text-accent'
                  : 'border-border bg-surface text-ink-muted hover:text-ink'}"
              >
                {opt.label}
              </button>
            {/each}
          </div>
        </div>

        <!-- Probe source -->
        <div class="space-y-1.5">
          <div class="text-[12px] font-medium text-ink-muted">公网出口探测策略</div>
          <div class="flex flex-wrap gap-1.5">
            <button
              type="button"
              disabled={saving}
              onclick={() => void patchConfig({ probeMode: 'global' }, '已切换为「代理/国际出口优先」')}
              class="rounded-lg border px-2.5 py-1 text-[12px] cursor-pointer {cfg.probeMode === 'global'
                ? 'border-accent bg-accent-soft font-medium text-accent'
                : 'border-border bg-surface text-ink-muted hover:text-ink'}"
            >
              代理 / 国际出口优先（推荐）
            </button>
            <button
              type="button"
              disabled={saving}
              onclick={() => void patchConfig({ probeMode: 'cn' }, '已切换为「国内直连优先」')}
              class="rounded-lg border px-2.5 py-1 text-[12px] cursor-pointer {cfg.probeMode === 'cn'
                ? 'border-accent bg-accent-soft font-medium text-accent'
                : 'border-border bg-surface text-ink-muted hover:text-ink'}"
            >
              国内直连优先 (ipip.net)
            </button>
          </div>
          <p class="text-[11px] text-ink-subtle">
            {cfg.probeMode === 'global'
              ? '优先探测 ipinfo.io → api4.ipify.org（挂 VPN / 代理时可准确捕捉节点切换）。'
              : '优先探测 myip.ipip.net（国内宽带直连/拨号换 IP 场景速度更快，带省市运营商）。'}
          </p>
        </div>
      </div>

      <!-- Watch targets & notification toggles -->
      <div class="flex flex-wrap items-center gap-2 border-t border-border pt-3.5">
        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ watchPublic: !cfg.watchPublic })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.watchPublic
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
        >
          <Globe size={12.5} />
          <span>监控公网 IP</span>
        </button>
        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ watchLan: !cfg.watchLan })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.watchLan
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
        >
          <Network size={12.5} />
          <span>监控局域网 / TUN IP</span>
        </button>

        <span class="mx-1 hidden h-4 w-px bg-border sm:inline"></span>

        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ notifyWindows: !cfg.notifyWindows })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.notifyWindows
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
          title="即使主窗口已关闭转入纯托盘，也会弹出 Windows 原生右下角通知"
        >
          <Bell size={12.5} />
          <span>Windows 系统通知</span>
        </button>
        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ notifyFloatBall: !cfg.notifyFloatBall })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.notifyFloatBall
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
        >
          <CircleDot size={12.5} />
          <span>悬浮球闪烁提醒</span>
        </button>
        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ notifyToast: !cfg.notifyToast })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.notifyToast
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
        >
          <span>应用内弹窗</span>
        </button>
        <button
          type="button"
          disabled={saving}
          onclick={() => void patchConfig({ soundOnChange: !cfg.soundOnChange })}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.soundOnChange
            ? 'border-accent/45 bg-accent-soft text-accent'
            : 'border-border bg-surface text-ink-muted'}"
        >
          <Volume2 size={12.5} />
          <span>提示音</span>
        </button>
      </div>

      {#if !isSimple}
        <!-- Optional expected public IP baseline -->
        <div class="flex flex-wrap items-center gap-2 border-t border-border pt-3.5">
          <span class="text-[12px] font-medium text-ink-muted">预期公网 IP 基准（可选）：</span>
          <input
            type="text"
            bind:value={expectedDraft}
            placeholder="留空表示仅在变化时提醒，例如 104.28.14.9"
            onkeydown={(e) => e.key === 'Enter' && void saveExpectedIp(expectedDraft)}
            class="min-w-[210px] flex-1 rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-[12px] text-ink outline-none focus:border-accent"
          />
          <button
            type="button"
            disabled={saving}
            onclick={() => void saveExpectedIp(expectedDraft)}
            class="rounded-lg border border-border bg-panel px-2.5 py-1.5 text-[12px] text-ink hover:border-accent hover:text-accent cursor-pointer"
          >
            保存基准
          </button>
          {#if snap?.publicIp}
            <button
              type="button"
              disabled={saving}
              onclick={() => void saveExpectedIp(snap?.publicIp ?? '')}
              class="rounded-lg border border-accent/40 bg-accent-soft px-2.5 py-1.5 text-[12px] text-accent hover:bg-accent hover:text-white cursor-pointer"
            >
              锁定当前 IP
            </button>
          {/if}
          {#if cfg.expectedPublicIp}
            <button
              type="button"
              disabled={saving}
              onclick={() => void saveExpectedIp('')}
              class="rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink-subtle hover:text-danger cursor-pointer"
            >
              清除
            </button>
          {/if}
        </div>
      {/if}

      <div class="flex items-start gap-2 rounded-lg border border-border bg-surface/45 px-3 py-2 text-[11.5px] text-ink-subtle">
        <Info size={13.5} class="mt-0.5 shrink-0 text-ink-muted" />
        <span>
          隐私说明：监控关闭时不发起任何外网请求。开启公网监控后仅向固定只读 HTTPS 端点（<code class="font-mono">ipinfo.io</code> / <code class="font-mono">api4.ipify.org</code> / <code class="font-mono">myip.ipip.net</code>）发送极简 GET 请求（禁用重定向、16 KB 上限），不上传任何本机数据；基准 IP 持久化在本地 SQLite，重启电脑后也能捕获隔夜 IP 变化。
        </span>
      </div>
    </section>
  {/if}

  <!-- 3. Change History Table (last 100 events) -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap items-center gap-2">
        <h3 class="text-[14px] font-semibold text-ink">IP 变更历史（最近 100 条）</h3>
        <div class="flex items-center gap-1 rounded-lg border border-border bg-surface p-0.5 text-[11.5px]">
          {#each [
            { id: 'all', label: `全部 (${events.length})` },
            { id: 'public', label: '公网' },
            { id: 'lan', label: '局域网' },
          ] as f}
            <button
              type="button"
              onclick={() => (filterKind = f.id as typeof filterKind)}
              class="rounded-md px-2 py-0.5 cursor-pointer {filterKind === f.id
                ? 'bg-panel font-medium text-ink shadow-xs ring-1 ring-border'
                : 'text-ink-subtle hover:text-ink'}"
            >
              {f.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="flex items-center gap-1.5">
        <button
          type="button"
          disabled={filteredEvents.length === 0}
          onclick={() => void copyHistoryText()}
          class="flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1 text-[11.5px] text-ink-muted hover:text-ink disabled:opacity-40 cursor-pointer"
        >
          <Copy size={12} />
          <span>复制记录</span>
        </button>
        <button
          type="button"
          disabled={events.length === 0}
          onclick={() => void clearHistory()}
          class="flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1 text-[11.5px] text-ink-muted hover:border-danger/45 hover:text-danger disabled:opacity-40 cursor-pointer"
        >
          <Trash2 size={12} />
          <span>清空</span>
        </button>
      </div>
    </div>

    {#if filteredEvents.length === 0}
      <div class="rounded-lg border border-dashed border-border py-10 text-center text-[12.5px] text-ink-subtle">
        暂无 IP 变更记录。点击上方「立即检测一次」记录初始基准 IP，开启持续监控后每次切换都会自动归档到这里。
      </div>
    {:else}
      <div class="max-h-[420px] overflow-auto rounded-lg border border-border">
        <table class="w-full text-left text-[12px]">
          <thead class="sticky top-0 bg-panel-alt text-[11px] text-ink-subtle border-b border-border">
            <tr>
              <th class="px-3 py-2 font-medium">时间</th>
              <th class="px-3 py-2 font-medium">类型</th>
              <th class="px-3 py-2 font-medium">变更详情（旧 → 新）</th>
              <th class="px-3 py-2 font-medium">归属地 / 说明</th>
              <th class="px-3 py-2 text-right font-medium">上次维持</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border">
            {#each filteredEvents as ev (ev.id)}
              <tr class="hover:bg-surface/60">
                <td class="whitespace-nowrap px-3 py-2 font-mono text-[11px] text-ink-muted tabular-nums">
                  {formatTimestamp(ev.timestamp)}
                </td>
                <td class="whitespace-nowrap px-3 py-2">
                  <span
                    class="rounded-full px-2 py-0.5 text-[10.5px] font-medium {ev.kind === 'public'
                      ? 'bg-accent-soft text-accent'
                      : 'bg-ok/15 text-ok'}"
                  >
                    {ev.kind === 'public' ? '公网' : '局域网'}
                  </span>
                </td>
                <td class="whitespace-nowrap px-3 py-2 font-mono text-[11.5px] tabular-nums">
                  {#if ev.oldIp}
                    <span class="text-ink-subtle">{maskIp(ev.oldIp, cfg?.maskIpInUi ?? false)}</span>
                    <span class="mx-1.5 text-accent">→</span>
                  {:else}
                    <span class="mr-1.5 rounded bg-surface px-1 py-0.5 text-[10px] text-ink-subtle ring-1 ring-border">基准</span>
                  {/if}
                  <button
                    type="button"
                    onclick={() => void copyIp(ev.newIp, 'IP')}
                    class="font-semibold hover:underline cursor-pointer {ev.expectedMismatch ? 'text-danger' : 'text-ink'}"
                    title="点击复制完整 IP"
                  >
                    {maskIp(ev.newIp, cfg?.maskIpInUi ?? false)}
                  </button>
                </td>
                <td class="px-3 py-2 text-ink-muted">
                  <div>{ev.newLocation || ev.note}</div>
                  {#if !isSimple && ev.newLocation && ev.note}
                    <div class="text-[10.5px] text-ink-subtle">{ev.note}{ev.source ? ` · ${ev.source}` : ''}</div>
                  {/if}
                </td>
                <td class="whitespace-nowrap px-3 py-2 text-right font-mono text-[11px] text-ink-subtle tabular-nums">
                  {ev.prevDurationSecs != null ? formatUptime(ev.prevDurationSecs) : '—'}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
</div>
