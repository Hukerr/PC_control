<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import {
    AlertTriangle,
    Battery,
    BatteryLow,
    Bell,
    BellOff,
    Bluetooth,
    CheckCircle2,
    ChevronDown,
    ChevronRight,
    Gamepad2,
    Headphones,
    Keyboard,
    Mouse,
    RefreshCw,
    Smartphone,
    Trash2,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type {
    BluetoothAlertEvent,
    BluetoothDeviceInfo,
    BluetoothGuardConfig,
    BluetoothGuardStatus,
    BluetoothGuardTick,
  } from '../../lib/types';

  let { isSimple }: { isSimple: boolean } = $props();

  const THRESH_PRESETS = [10, 15, 20, 25, 30];
  const INTERVAL_PRESETS = [
    { v: 60, label: '1 分钟' },
    { v: 180, label: '3 分钟（推荐）' },
    { v: 300, label: '5 分钟' },
    { v: 600, label: '10 分钟' },
  ];

  let status = $state<BluetoothGuardStatus | null>(null);
  let devices = $state<BluetoothDeviceInfo[]>([]);
  let events = $state<BluetoothAlertEvent[]>([]);
  let loading = $state(false);
  let saving = $state(false);
  let showNoBattery = $state(false);

  let unlistenTick: UnlistenFn | null = null;
  let unlistenCfg: UnlistenFn | null = null;

  let cfg = $derived(status?.config ?? null);
  let withBattery = $derived(devices.filter((d) => d.batteryPercent !== null));
  let withoutBattery = $derived(devices.filter((d) => d.batteryPercent === null));
  let connectedCount = $derived(devices.filter((d) => d.connected).length);

  function kindLabel(kind: string): string {
    switch (kind) {
      case 'audio':
        return '音频 / 耳机';
      case 'phone':
        return '手机 / 平板';
      case 'mouse':
        return '无线鼠标';
      case 'keyboard':
        return '无线键盘';
      case 'gamepad':
        return '游戏手柄';
      default:
        return '蓝牙外设';
    }
  }

  function batTone(pct: number, thresh: number): { text: string; bar: string; border: string } {
    if (pct <= thresh) {
      return {
        text: 'text-danger',
        bar: 'bg-danger',
        border: 'border-danger/40 bg-danger/8',
      };
    }
    if (pct <= Math.max(thresh + 20, 45)) {
      return {
        text: 'text-warn',
        bar: 'bg-warn',
        border: 'border-border bg-surface/50',
      };
    }
    return {
      text: 'text-ok',
      bar: 'bg-ok',
      border: 'border-border bg-surface/50',
    };
  }

  async function load(emitAlerts = false) {
    if (!appStore.inTauri) return;
    loading = true;
    try {
      const st = emitAlerts
        ? await api.refreshBluetoothDevices(true)
        : await api.getBluetoothStatus();
      status = st;
      devices = st.devices ?? [];
      events = st.events ?? [];
    } catch (err) {
      appStore.pushToast('error', `读取蓝牙电量失败：${formatApiError(err)}`);
    } finally {
      loading = false;
    }
  }

  async function savePatch(patch: Partial<BluetoothGuardConfig>, toastMsg?: string) {
    if (!cfg || !appStore.inTauri) return;
    saving = true;
    try {
      const next: BluetoothGuardConfig = { ...cfg, ...patch };
      const st = await api.saveBluetoothConfig(next);
      status = st;
      devices = st.devices ?? devices;
      events = st.events ?? events;
      if (toastMsg) appStore.pushToast('ok', toastMsg);
    } catch (err) {
      appStore.pushToast('error', `保存蓝牙提醒配置失败：${formatApiError(err)}`);
    } finally {
      saving = false;
    }
  }

  async function toggleIgnore(dev: BluetoothDeviceInfo) {
    if (!cfg) return;
    const id = dev.id.toLowerCase();
    const exists = cfg.ignoredIds.includes(id);
    const next = exists ? cfg.ignoredIds.filter((x) => x !== id) : [...cfg.ignoredIds, id];
    await savePatch(
      { ignoredIds: next },
      exists ? `已恢复「${dev.name}」低电量提醒` : `已静默「${dev.name}」低电量提醒`,
    );
  }

  async function clearEvents() {
    if (!appStore.inTauri) return;
    try {
      await api.clearBluetoothEvents();
      events = [];
      appStore.pushToast('info', '已清空蓝牙低电量提醒日志');
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    }
  }

  onMount(async () => {
    await load(false);
    if (!appStore.inTauri) return;
    unlistenTick = await listen<BluetoothGuardTick>('windeck://bt-tick', (e) => {
      const t = e.payload;
      if (!t) return;
      devices = t.devices ?? devices;
      if (status) {
        status = { ...status, running: t.running, sampledAt: t.sampledAt, lowCount: t.lowCount };
      }
      if (t.newEvents?.length) {
        events = [...t.newEvents, ...events].slice(0, 25);
      }
    });
    unlistenCfg = await listen<BluetoothGuardConfig>('windeck://bt-config', (e) => {
      if (e.payload && status) {
        status = { ...status, config: e.payload, running: e.payload.enabled };
      }
    });
  });

  onDestroy(() => {
    unlistenTick?.();
    unlistenCfg?.();
  });
</script>

<div class="space-y-4">
  <section class="rounded-xl border border-border bg-panel p-4 space-y-4">
    <!-- Header -->
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-[260px] flex-1 space-y-1">
        <div class="flex flex-wrap items-center gap-2">
          <div class="flex h-7 w-7 items-center justify-center rounded-lg border border-border bg-surface text-accent">
            <Bluetooth size={15} />
          </div>
          <h3 class="text-[14.5px] font-semibold text-ink">
            {isSimple ? '蓝牙外设电量与低电量提醒' : '蓝牙外设电量 · CfgMgr32 免驱动监测'}
          </h3>
          {#if (status?.lowCount ?? 0) > 0}
            <span class="inline-flex items-center gap-1 rounded-full border border-danger/40 bg-danger/15 px-2.5 py-0.5 text-[11px] font-semibold text-danger">
              <AlertTriangle size={11.5} />
              {status?.lowCount} 台低电量
            </span>
          {:else if cfg?.enabled}
            <span class="inline-flex items-center gap-1 rounded-full border border-ok/35 bg-ok/12 px-2.5 py-0.5 text-[11px] font-medium text-ok">
              <CheckCircle2 size={11.5} />
              后台提醒中
            </span>
          {:else}
            <span class="rounded-full border border-border bg-surface px-2.5 py-0.5 text-[11px] text-ink-subtle">
              未开后台提醒（零唤醒）
            </span>
          {/if}
        </div>
        <p class="text-[12px] text-ink-subtle">
          直接读取 Windows <code class="font-mono text-[11px]">DEVPKEY_Bluetooth_Battery</code> 并按设备容器合并去重，免额外驱动与常驻工具。
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2 shrink-0">
        <button
          type="button"
          onclick={() =>
            void savePatch(
              { enabled: !(cfg?.enabled ?? false) },
              cfg?.enabled ? '已关闭蓝牙低电量后台提醒' : '已开启蓝牙低电量后台提醒',
            )}
          disabled={saving || !cfg}
          class="flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-[12px] font-medium cursor-pointer disabled:opacity-50 {cfg?.enabled
            ? 'border-ok/40 bg-ok/12 text-ok hover:bg-ok/18'
            : 'border-border bg-surface text-ink hover:border-accent'}"
        >
          {#if cfg?.enabled}
            <Bell size={13.5} />
            <span>停止提醒</span>
          {:else}
            <BellOff size={13.5} />
            <span>开启低电量提醒</span>
          {/if}
        </button>
        <button
          type="button"
          onclick={() => void load(false)}
          disabled={loading || !appStore.inTauri}
          class="flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-accent-ink hover:opacity-90 disabled:opacity-50 cursor-pointer"
        >
          <RefreshCw size={13} class={loading ? 'animate-spin' : ''} />
          <span>{loading ? '读取中…' : '立即刷新'}</span>
        </button>
      </div>
    </div>

    <!-- KPI strip -->
    <div class="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[11px] text-ink-subtle">支持电量上报</div>
        <div class="mt-1 font-mono text-[18px] font-semibold text-ink tabular-nums">
          {withBattery.length} <span class="text-[11.5px] font-normal text-ink-subtle">/ {devices.length} 台蓝牙设备</span>
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[11px] text-ink-subtle">当前在线已连接</div>
        <div class="mt-1 font-mono text-[18px] font-semibold text-ok tabular-nums">{connectedCount}</div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[11px] text-ink-subtle">低电量预警 (≤ {cfg?.lowThresholdPct ?? 20}%)</div>
        <div class="mt-1 font-mono text-[18px] font-semibold tabular-nums {(status?.lowCount ?? 0) > 0 ? 'text-danger' : 'text-ink'}">
          {status?.lowCount ?? 0}
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[11px] text-ink-subtle">上次采样时间</div>
        <div class="mt-1 font-mono text-[16px] font-semibold text-ink tabular-nums">
          {status?.sampledAt || '—'}
        </div>
      </div>
    </div>

    <!-- Guard Policy -->
    {#if cfg}
      <div class="rounded-xl border border-border bg-surface/45 p-3.5 space-y-3">
        <div class="grid gap-3 md:grid-cols-2">
          <div class="space-y-1.5">
            <div class="text-[11.5px] font-medium text-ink">低电量提醒阈值</div>
            <div class="flex flex-wrap gap-1.5">
              {#each THRESH_PRESETS as p (p)}
                <button
                  type="button"
                  onclick={() => void savePatch({ lowThresholdPct: p })}
                  disabled={saving}
                  class="rounded-md px-2.5 py-1 font-mono text-[11px] cursor-pointer {cfg.lowThresholdPct === p
                    ? 'bg-accent text-accent-ink font-semibold'
                    : 'border border-border bg-panel text-ink-muted hover:text-ink'}"
                >
                  ≤ {p}%
                </button>
              {/each}
            </div>
          </div>

          <div class="space-y-1.5">
            <div class="text-[11.5px] font-medium text-ink">后台巡检间隔（同设备 30 分钟冷却防刷屏）</div>
            <div class="flex flex-wrap gap-1.5">
              {#each INTERVAL_PRESETS as opt (opt.v)}
                <button
                  type="button"
                  onclick={() => void savePatch({ intervalSecs: opt.v })}
                  disabled={saving}
                  class="rounded-md px-2.5 py-1 text-[11px] cursor-pointer {cfg.intervalSecs === opt.v
                    ? 'bg-accent text-accent-ink font-semibold'
                    : 'border border-border bg-panel text-ink-muted hover:text-ink'}"
                >
                  {opt.label}
                </button>
              {/each}
            </div>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-4 border-t border-border/60 pt-2.5 text-[11.5px] text-ink-muted">
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.onlyConnected}
              onchange={(e) =>
                void savePatch({ onlyConnected: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>仅提醒当前已连接设备（避免离线旧缓存误报）</span>
          </label>
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.notifyWindows}
              onchange={(e) =>
                void savePatch({ notifyWindows: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>Windows 系统气泡通知</span>
          </label>
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.notifyToast}
              onchange={(e) =>
                void savePatch({ notifyToast: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>窗口内 Toast 提示</span>
          </label>
        </div>
      </div>
    {/if}

    <!-- Devices with Battery -->
    {#if withBattery.length === 0}
      <div class="rounded-xl border border-dashed border-border bg-surface/35 px-4 py-8 text-center space-y-1">
        <Battery size={22} class="mx-auto text-ink-subtle opacity-60" />
        <div class="text-[13px] font-medium text-ink-muted">暂未检测到带电量上报的蓝牙设备</div>
        <p class="text-[11.5px] text-ink-subtle">
          仅支持 HFP（免提协议）或 BLE Battery Service 的耳机、键鼠、手柄与手机会上报电量百分比。
        </p>
      </div>
    {:else}
      <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {#each withBattery as dev (dev.id)}
          {@const pct = dev.batteryPercent ?? 0}
          {@const tone = batTone(pct, cfg?.lowThresholdPct ?? 20)}
          <div class="rounded-xl border p-3.5 space-y-2.5 transition-colors {tone.border}">
            <div class="flex items-start justify-between gap-2">
              <div class="flex items-center gap-2.5 min-w-0">
                <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-border bg-panel text-accent">
                  {#if dev.kind === 'audio'}<Headphones size={15} />
                  {:else if dev.kind === 'phone'}<Smartphone size={15} />
                  {:else if dev.kind === 'mouse'}<Mouse size={15} />
                  {:else if dev.kind === 'keyboard'}<Keyboard size={15} />
                  {:else if dev.kind === 'gamepad'}<Gamepad2 size={15} />
                  {:else}<Bluetooth size={15} />{/if}
                </div>
                <div class="min-w-0">
                  <div class="truncate text-[13px] font-semibold text-ink" title={dev.name}>{dev.name}</div>
                  <div class="flex flex-wrap items-center gap-1.5 text-[10.5px] text-ink-subtle">
                    <span>{kindLabel(dev.kind)}</span>
                    {#if dev.isBle}
                      <span class="rounded bg-panel px-1 font-mono text-[9.5px] ring-1 ring-border">BLE</span>
                    {/if}
                  </div>
                </div>
              </div>
              <button
                type="button"
                onclick={() => void toggleIgnore(dev)}
                title={dev.ignored ? '点击恢复低电量提醒' : '点击静默此设备低电量提醒'}
                class="rounded-md border border-border bg-panel p-1.5 text-ink-subtle hover:text-ink cursor-pointer"
              >
                {#if dev.ignored}
                  <BellOff size={12.5} class="text-warn" />
                {:else}
                  <Bell size={12.5} />
                {/if}
              </button>
            </div>

            <div class="space-y-1">
              <div class="flex items-baseline justify-between">
                <span class="inline-flex items-center gap-1 font-mono text-[20px] font-bold tabular-nums {tone.text}">
                  {#if dev.isLow}<BatteryLow size={17} />{/if}
                  {pct}%
                </span>
                <span class="rounded-full px-2 py-0.5 text-[10px] font-medium {dev.connected
                  ? 'bg-ok/15 text-ok'
                  : 'bg-panel text-ink-subtle ring-1 ring-border'}">
                  {dev.connected ? '已连接 · 实时' : '离线 · 上次缓存'}
                </span>
              </div>
              <div class="h-2 overflow-hidden rounded-full bg-border">
                <div
                  class="h-full rounded-full transition-all duration-300 {tone.bar}"
                  style="width: {Math.max(2, Math.min(100, pct))}%"
                ></div>
              </div>
            </div>

            <div class="flex items-center justify-between text-[10.5px] text-ink-subtle">
              <span>{dev.lastConnected ? `上次连接 ${dev.lastConnected}` : '系统已缓存电量'}</span>
              {#if dev.ignored}
                <span class="text-warn">已静默提醒</span>
              {:else if dev.isLow && !dev.connected && cfg?.onlyConnected}
                <span>离线暂不提醒</span>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/if}

    <!-- Other paired BT devices without battery telemetry -->
    {#if withoutBattery.length > 0}
      <div class="rounded-lg border border-border bg-surface/35">
        <button
          type="button"
          onclick={() => (showNoBattery = !showNoBattery)}
          class="flex w-full items-center justify-between px-3 py-2 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          <span class="inline-flex items-center gap-1.5">
            {#if showNoBattery}<ChevronDown size={13.5} />{:else}<ChevronRight size={13.5} />{/if}
            <span>其他已配对蓝牙设备（{withoutBattery.length} 台未上报电量）</span>
          </span>
          <span class="text-[10.5px] text-ink-subtle">设备固件未暴露 HFP / BLE 电池服务</span>
        </button>
        {#if showNoBattery}
          <div class="grid gap-2 border-t border-border/60 p-3 sm:grid-cols-2 lg:grid-cols-3">
            {#each withoutBattery as dev (dev.id)}
              <div class="flex items-center justify-between gap-2 rounded-lg border border-border/70 bg-panel/70 px-3 py-2 text-[11.5px]">
                <div class="min-w-0">
                  <div class="truncate font-medium text-ink">{dev.name}</div>
                  <div class="text-[10px] text-ink-subtle">
                    {kindLabel(dev.kind)}{dev.lastConnected ? ` · ${dev.lastConnected}` : ''}
                  </div>
                </div>
                <span class="shrink-0 rounded px-1.5 py-0.5 text-[10px] {dev.connected
                  ? 'bg-ok/15 text-ok'
                  : 'bg-surface text-ink-subtle'}">
                  {dev.connected ? '在线' : '离线'}
                </span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </section>

  <!-- Alert History -->
  <section class="rounded-xl border border-border bg-panel p-4 space-y-2.5">
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-[13.5px] font-semibold text-ink">低电量提醒记录（最近 {events.length} 条）</h3>
      {#if events.length > 0}
        <button
          type="button"
          onclick={() => void clearEvents()}
          class="inline-flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1 text-[11px] text-ink-muted hover:text-danger cursor-pointer"
        >
          <Trash2 size={12} /><span>清空</span>
        </button>
      {/if}
    </div>
    {#if events.length === 0}
      <div class="rounded-lg border border-dashed border-border bg-surface/30 py-5 text-center text-[11.5px] text-ink-subtle">
        暂无低电量触发记录。当电量回升至「阈值 + 10%」以上会自动重置防刷屏状态。
      </div>
    {:else}
      <div class="space-y-1.5">
        {#each events as ev (ev.id)}
          <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/80 bg-surface/40 px-3 py-2 text-[11.5px]">
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-mono text-[10.5px] text-ink-subtle tabular-nums">{ev.timestamp}</span>
              <span class="rounded border border-danger/35 bg-danger/12 px-1.5 py-0.5 font-mono text-[10.5px] font-semibold text-danger">
                {ev.batteryPercent}%
              </span>
              <span class="text-ink">{ev.summary}</span>
            </div>
            <span class="text-[10.5px] text-ink-subtle">{ev.connected ? '在线触发' : '缓存触发'}</span>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>
