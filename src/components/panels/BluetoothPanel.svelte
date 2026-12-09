<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import {
    AlertTriangle,
    Battery,
    BatteryCharging,
    BatteryLow,
    Bell,
    BellOff,
    Bluetooth,
    Check,
    CheckCircle2,
    ChevronDown,
    ChevronRight,
    Copy,
    EyeOff,
    Gamepad2,
    Headphones,
    Info,
    Keyboard,
    Mouse,
    Radio,
    RefreshCw,
    RotateCcw,
    Smartphone,
    Trash2,
    Usb,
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

  type TransportFilter = 'all' | '2.4g' | 'bt';

  let status = $state<BluetoothGuardStatus | null>(null);
  let devices = $state<BluetoothDeviceInfo[]>([]);
  let events = $state<BluetoothAlertEvent[]>([]);
  let loading = $state(false);
  let saving = $state(false);
  let showNoBattery = $state(false);
  let showHidden = $state(false);
  let showProtocolInfo = $state(false);
  let filter = $state<TransportFilter>('all');
  let copiedId = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  let unlistenTick: UnlistenFn | null = null;
  let unlistenCfg: UnlistenFn | null = null;

  function isBtTransport(d: BluetoothDeviceInfo): boolean {
    const tr = (d.transport || (d.isBle ? 'ble' : 'bluetooth')).toLowerCase();
    return tr === 'bluetooth' || tr === 'ble';
  }

  function is24gOrUsb(d: BluetoothDeviceInfo): boolean {
    return !isBtTransport(d);
  }

  let cfg = $derived(status?.config ?? null);
  let hiddenIds = $derived(cfg?.hiddenIds ?? []);
  let hiddenLabels = $derived(cfg?.hiddenLabels ?? {});
  let withBattery = $derived(devices.filter((d) => d.batteryPercent !== null));
  let withoutBattery = $derived(devices.filter((d) => d.batteryPercent === null));
  let wireless24gWithBat = $derived(withBattery.filter(is24gOrUsb).length);
  let btWithBat = $derived(withBattery.filter(isBtTransport).length);
  let filteredWithBattery = $derived(
    filter === 'all'
      ? withBattery
      : filter === '2.4g'
        ? withBattery.filter(is24gOrUsb)
        : withBattery.filter(isBtTransport),
  );
  let filteredWithoutBattery = $derived(
    filter === 'all'
      ? withoutBattery
      : filter === '2.4g'
        ? withoutBattery.filter(is24gOrUsb)
        : withoutBattery.filter(isBtTransport),
  );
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
        return '键盘';
      case 'gamepad':
        return '游戏手柄';
      default:
        return '无线外设';
    }
  }

  function transportMeta(dev: BluetoothDeviceInfo): { label: string; cls: string } {
    const tr = (dev.transport || (dev.isBle ? 'ble' : 'bluetooth')).toLowerCase();
    switch (tr) {
      case '2.4g':
        return {
          label: '2.4G',
          cls: 'border border-accent/35 bg-accent/12 text-accent font-semibold',
        };
      case 'xinput':
        return {
          label: '2.4G · XInput',
          cls: 'border border-ok/35 bg-ok/12 text-ok font-medium',
        };
      case 'usb':
        return {
          label: 'USB',
          cls: 'border border-border bg-panel text-ink-muted',
        };
      case 'ble':
        return {
          label: 'BLE',
          cls: 'border border-border bg-panel text-ink-subtle',
        };
      default:
        return {
          label: '蓝牙',
          cls: 'border border-border bg-panel text-ink-subtle',
        };
    }
  }

  function batTone(
    pct: number,
    thresh: number,
    chargingStatus: string,
  ): { text: string; bar: string; border: string } {
    if (chargingStatus === 'charging' || chargingStatus === 'full') {
      return {
        text: 'text-ok',
        bar: 'bg-ok',
        border: 'border-ok/35 bg-ok/6',
      };
    }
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

  function statusPill(dev: BluetoothDeviceInfo): { label: string; cls: string } {
    if (dev.connected && dev.chargingStatus === 'charging') {
      return { label: '充电中', cls: 'bg-ok/15 text-ok' };
    }
    if (dev.connected && dev.chargingStatus === 'full') {
      return { label: '已充满', cls: 'bg-ok/15 text-ok' };
    }
    if (dev.connected && dev.chargingStatus === 'error') {
      return { label: '充电异常', cls: 'bg-danger/15 text-danger' };
    }
    if (dev.connected) {
      return { label: '已连接 · 实时', cls: 'bg-ok/15 text-ok' };
    }
    return {
      label: is24gOrUsb(dev) ? '休眠 / 离线 · 缓存' : '离线 · 上次缓存',
      cls: 'bg-panel text-ink-subtle ring-1 ring-border',
    };
  }

  async function copyVidPid(dev: BluetoothDeviceInfo) {
    if (!dev.vidPid) return;
    const text = `${dev.name} (${dev.vidPid})`;
    try {
      await navigator.clipboard.writeText(text);
      copiedId = dev.id;
      if (copyTimer) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copiedId = null;
      }, 1800);
      appStore.pushToast('info', `已复制：${text}`);
    } catch {
      appStore.pushToast('warn', `设备标识：${text}`);
    }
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
      appStore.pushToast('error', `读取无线外设电量失败：${formatApiError(err)}`);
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
      appStore.btTick = {
        running: st.running,
        sampledAt: st.sampledAt,
        devices: st.devices ?? devices,
        lowCount: st.lowCount,
        newEvents: [],
      };
      if (toastMsg) appStore.pushToast('ok', toastMsg);
    } catch (err) {
      appStore.pushToast('error', `保存低电量提醒配置失败：${formatApiError(err)}`);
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

  async function hideDevice(dev: BluetoothDeviceInfo) {
    if (!cfg || saving) return;
    const id = dev.id.toLowerCase();
    const curHidden = cfg.hiddenIds ?? [];
    if (curHidden.includes(id)) return;
    const nextHidden = [...curHidden, id];
    const nextLabels = { ...(cfg.hiddenLabels ?? {}), [id]: dev.name };
    await savePatch(
      { hiddenIds: nextHidden, hiddenLabels: nextLabels },
      `已隐藏「${dev.name}」并清除本地电量缓存（不影响系统蓝牙配对，可在底部恢复）`,
    );
  }

  async function restoreHiddenDevice(id: string) {
    if (!cfg || saving) return;
    const label = (cfg.hiddenLabels ?? {})[id] || id;
    const nextHidden = (cfg.hiddenIds ?? []).filter((x) => x !== id);
    const nextLabels = { ...(cfg.hiddenLabels ?? {}) };
    delete nextLabels[id];
    await savePatch(
      { hiddenIds: nextHidden, hiddenLabels: nextLabels },
      `已恢复显示「${label}」`,
    );
    if (nextHidden.length === 0) showHidden = false;
  }

  async function restoreAllHidden() {
    if (!cfg || saving || hiddenIds.length === 0) return;
    const count = hiddenIds.length;
    await savePatch(
      { hiddenIds: [], hiddenLabels: {} },
      `已恢复全部 ${count} 台已隐藏设备`,
    );
    showHidden = false;
  }

  async function clearEvents() {
    if (!appStore.inTauri) return;
    try {
      await api.clearBluetoothEvents();
      events = [];
      appStore.pushToast('info', '已清空低电量提醒日志');
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    }
  }

  onMount(async () => {
    appStore.acquireBtHotplug();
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
    appStore.releaseBtHotplug();
    unlistenTick?.();
    unlistenCfg?.();
    if (copyTimer) clearTimeout(copyTimer);
  });
</script>

<div class="space-y-4">
  <section class="rounded-xl border border-border bg-panel p-4 space-y-4">
    <!-- Header -->
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-[260px] flex-1 space-y-1">
        <div class="flex flex-wrap items-center gap-2">
          <div class="flex h-7 w-7 items-center justify-center rounded-lg border border-border bg-surface text-accent">
            <Radio size={15} />
          </div>
          <h3 class="text-[14.5px] font-semibold text-ink">
            {isSimple ? '无线外设电量与低电量提醒（蓝牙 / 2.4G）' : '无线外设电量 · 蓝牙 & 2.4G HID 免驱动监测'}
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
          {#if status?.hotplugActive}
            <span
              class="inline-flex items-center gap-1 rounded-full border border-accent/35 bg-accent/10 px-2 py-0.5 text-[10.5px] font-medium text-accent"
              title="已监听 Windows WM_DEVICECHANGE（HID/USB/蓝牙），插拔接收器约 1.2 秒后自动刷新，空闲零轮询"
            >
              <Radio size={10.5} />
              热插拔自动识别
            </span>
          {/if}
        </div>
        <p class="text-[12px] text-ink-subtle">
          免装厂商全家桶与内核驱动：支持蓝牙/BLE 与主流 2.4G（罗技 / 雷蛇 / 华硕 ROG / 赛睿 / HyperX / 海盗船 / ATK·VXE·VGN·Pulsar·Lamzu / 迈从 / Xbox / 索尼 / Switch / 标准 HID），插拔自动刷新、休眠保留缓存。
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2 shrink-0">
        <button
          type="button"
          onclick={() =>
            void savePatch(
              { enabled: !(cfg?.enabled ?? false) },
              cfg?.enabled ? '已关闭外设低电量后台提醒' : '已开启外设低电量后台提醒',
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
        <div class="text-[11px] text-ink-subtle">已获取电量</div>
        <div class="mt-1 font-mono text-[18px] font-semibold text-ink tabular-nums">
          {withBattery.length}
          <span class="text-[11.5px] font-normal text-ink-subtle">/ {devices.length} 台外设</span>
        </div>
        {#if withBattery.length > 0}
          <div class="mt-0.5 text-[10.5px] text-ink-subtle">
            2.4G/USB {wireless24gWithBat} 台 · 蓝牙 {btWithBat} 台
          </div>
        {/if}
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
            <div class="text-[11.5px] font-medium text-ink">低电量提醒阈值（充电中自动免打扰）</div>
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

        <div class="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-border/60 pt-2.5 text-[11.5px] text-ink-muted">
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.includeWireless24g ?? true}
              onchange={(e) =>
                void savePatch({
                  includeWireless24g: (e.currentTarget as HTMLInputElement).checked,
                })}
              class="accent-accent cursor-pointer"
            />
            <span>同时扫描 2.4G / USB 无线外设（只读 HID）</span>
          </label>
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.onlyConnected}
              onchange={(e) =>
                void savePatch({ onlyConnected: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>仅提醒在线设备（休眠缓存不误报）</span>
          </label>
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.notifyWindows}
              onchange={(e) =>
                void savePatch({ notifyWindows: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>Windows 气泡通知</span>
          </label>
          <label class="inline-flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              checked={cfg.notifyToast}
              onchange={(e) =>
                void savePatch({ notifyToast: (e.currentTarget as HTMLInputElement).checked })}
              class="accent-accent cursor-pointer"
            />
            <span>窗口内 Toast</span>
          </label>
        </div>
      </div>
    {/if}

    <!-- Transport Filter Chips -->
    {#if devices.length > 0}
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-1.5">
          {#each [
            { id: 'all', label: `全部 (${withBattery.length})` },
            { id: '2.4g', label: `2.4G / USB (${wireless24gWithBat})` },
            { id: 'bt', label: `蓝牙 / BLE (${btWithBat})` },
          ] as opt (opt.id)}
            <button
              type="button"
              onclick={() => (filter = opt.id as TransportFilter)}
              class="inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[11.5px] font-medium cursor-pointer transition-colors {filter === opt.id
                ? 'bg-accent text-accent-ink'
                : 'border border-border bg-surface text-ink-muted hover:text-ink'}"
            >
              {#if opt.id === '2.4g'}<Radio size={11.5} />
              {:else if opt.id === 'bt'}<Bluetooth size={11.5} />{/if}
              <span>{opt.label}</span>
            </button>
          {/each}
        </div>
        <button
          type="button"
          onclick={() => (showProtocolInfo = !showProtocolInfo)}
          class="inline-flex items-center gap-1 text-[11px] text-ink-subtle hover:text-accent cursor-pointer"
        >
          <Info size={12} />
          <span>支持哪些 2.4G 协议？</span>
        </button>
      </div>
    {/if}

    {#if showProtocolInfo}
      <div class="rounded-lg border border-border bg-surface/50 px-3.5 py-2.5 text-[11.5px] leading-relaxed text-ink-muted space-y-1">
        <div class="font-medium text-ink">已内置主流品牌只读免驱动协议（200+ 已核验 PID，零写配置、不抢占独占句柄、支持热插拔自动识别）</div>
        <ul class="grid gap-x-7 gap-y-1 sm:grid-cols-2 list-disc pl-4 text-[11px]">
          <li><strong class="text-ink">蓝牙 / BLE（全品牌）</strong>：支持 HFP 免提或 BLE GATT Battery Service 的耳机、键鼠、手柄、手机。</li>
          <li><strong class="text-ink">Logitech 罗技（全系自动）</strong>：Lightspeed / Unifying / Logi Bolt / Nano 接收器及直连线（HID++ 1.0 &amp; 2.0：<code class="font-mono">0x1004</code> / <code class="font-mono">0x1000</code> / <code class="font-mono">0x1001</code> 电压曲线）。</li>
          <li><strong class="text-ink">Razer 雷蛇</strong>：70+ HyperSpeed 无线键鼠与 4K/8K 接收器（Viper / DeathAdder / Basilisk / Orochi / Naga / Cobra / Pro Click / BlackWidow / DeathStalker）。</li>
          <li><strong class="text-ink">ASUS ROG 华硕</strong>：<strong>OMNI 多设备接收器</strong>（<code class="font-mono">1ACE</code>）及 60+ 键鼠（Azoth / Falchion / Scope II 96 / Harpe Ace / Keris / Gladius / Chakram / Pugio II / Spatha X / Impact）。</li>
          <li><strong class="text-ink">SteelSeries 赛睿</strong>：Arctis 1/7/7P/7X/7+/9/Pro/GameBuds、Nova 3P/5/7（含 Gen 2）/Pro Wireless 耳机，以及 Aerox 3/5/9、Prime、Rival 3/650 无线鼠标。</li>
          <li><strong class="text-ink">HyperX 极度未知</strong>：Cloud II Wireless（HP &amp; Kingston 版）、Cloud Alpha Wireless、Cloud Flight 2.4G 耳机。</li>
          <li><strong class="text-ink">Corsair 海盗船</strong>：Void / Void Pro / Void Elite / HS70 系列无线耳机（18 个 PID，同步识别麦克风静音位）。</li>
          <li><strong class="text-ink">CompX / Nordic 方案鼠标</strong>：VXE R1/MAD R、ATK F1/X1/A9/Zero、VGN F1、Pulsar、Lamzu、Scyrox、Zaopin、Ninjutso、Darmoshark、黑爵 AJ139/159/199、雷神、Attack Shark X11/R1、多彩 M900 Pro。</li>
          <li><strong class="text-ink">MCHOSE 迈从</strong>：X9 / V9 Pro 2.4G 无线耳机与 G98 V2 2.4G 无线键盘。</li>
          <li><strong class="text-ink">游戏手柄 &amp; 索尼耳机</strong>：Xbox / XInput 2.4G 手柄与耳机、Sony DualSense / DualShock 4（含 <code class="font-mono">0BA0</code> 接收器 &amp; 蓝牙）、PULSE 3D、Nintendo Switch Pro / Joy-Con。</li>
          <li><strong class="text-ink">标准 USB HID Battery</strong>：遵循 USB-IF <code class="font-mono">0x06/0x20</code> 或 <code class="font-mono">0x85</code> 电量描述符的通用 2.4G 外设与 UPS。</li>
        </ul>
        <p class="text-[10.5px] text-ink-subtle pt-0.5">
          说明：2.4G 接收器在 Windows 下无统一强制电量接口；仅对上游开源驱动已验证的 PID / 协议发只读查询，绝不对未知设备盲发指令。未收录私有协议的外设插上后会自动出现在下方折叠栏，可一键复制 <code class="font-mono">VID:PID</code> 反馈补充。
        </p>
      </div>
    {/if}

    <!-- Devices with Battery -->
    {#if filteredWithBattery.length === 0}
      <div class="rounded-xl border border-dashed border-border bg-surface/35 px-4 py-8 text-center space-y-1">
        <Battery size={22} class="mx-auto text-ink-subtle opacity-60" />
        <div class="text-[13px] font-medium text-ink-muted">
          {#if filter === '2.4g'}
            暂未检测到支持电量读取的 2.4G / USB 外设
          {:else if filter === 'bt'}
            暂未检测到带电量上报的蓝牙设备
          {:else}
            暂未检测到带电量上报的无线外设
          {/if}
        </div>
        <p class="text-[11.5px] text-ink-subtle">
          {#if filter === '2.4g'}
            若设备正在深度休眠，轻晃鼠标或按任意键唤醒后点「立即刷新」；未收录私有协议的接收器可在下方折叠栏查看 VID:PID。
          {:else}
            支持蓝牙 HFP / BLE，以及罗技、雷蛇、华硕 ROG、赛睿、HyperX、海盗船、ATK/VXE/VGN/Pulsar/Lamzu、迈从、Xbox、索尼、Switch 与标准 HID 电量设备。
          {/if}
        </p>
      </div>
    {:else}
      <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {#each filteredWithBattery as dev (dev.id)}
          {@const pct = dev.batteryPercent ?? 0}
          {@const chg = dev.chargingStatus || 'unknown'}
          {@const tone = batTone(pct, cfg?.lowThresholdPct ?? 20, chg)}
          {@const tmeta = transportMeta(dev)}
          {@const spill = statusPill(dev)}
          {@const isCharging = chg === 'charging' || chg === 'full'}
          <div class="rounded-xl border p-3.5 space-y-2.5 transition-colors {tone.border}">
            <div class="flex items-start justify-between gap-2">
              <div class="flex items-center gap-2.5 min-w-0">
                <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-border bg-panel text-accent">
                  {#if dev.kind === 'audio'}<Headphones size={15} />
                  {:else if dev.kind === 'phone'}<Smartphone size={15} />
                  {:else if dev.kind === 'mouse'}<Mouse size={15} />
                  {:else if dev.kind === 'keyboard'}<Keyboard size={15} />
                  {:else if dev.kind === 'gamepad'}<Gamepad2 size={15} />
                  {:else if dev.transport === 'usb'}<Usb size={15} />
                  {:else if is24gOrUsb(dev)}<Radio size={15} />
                  {:else}<Bluetooth size={15} />{/if}
                </div>
                <div class="min-w-0">
                  <div class="truncate text-[13px] font-semibold text-ink" title={dev.name}>{dev.name}</div>
                  <div class="mt-0.5 flex flex-wrap items-center gap-1 text-[10px] text-ink-subtle">
                    <span class="rounded px-1.5 py-[1px] font-mono text-[9.5px] {tmeta.cls}">{tmeta.label}</span>
                    <span>{kindLabel(dev.kind)}</span>
                    {#if dev.rechargeable === false}
                      <span class="rounded bg-panel px-1 text-[9.5px] ring-1 ring-border">干电池</span>
                    {/if}
                    {#if dev.voltageMv}
                      <span class="rounded bg-panel px-1 font-mono text-[9.5px] ring-1 ring-border">{dev.voltageMv}mV</span>
                    {/if}
                  </div>
                </div>
              </div>
              <div class="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  onclick={() => void toggleIgnore(dev)}
                  disabled={saving}
                  title={dev.ignored ? '点击恢复低电量提醒' : '点击静默此设备低电量提醒'}
                  class="rounded-md border border-border bg-panel p-1.5 text-ink-subtle hover:text-ink disabled:opacity-45 cursor-pointer"
                >
                  {#if dev.ignored}
                    <BellOff size={12.5} class="text-warn" />
                  {:else}
                    <Bell size={12.5} />
                  {/if}
                </button>
                <button
                  type="button"
                  onclick={() => void hideDevice(dev)}
                  disabled={saving}
                  title="从列表隐藏并清除本地缓存（不影响系统蓝牙配对，可在底部随时恢复）"
                  aria-label={`隐藏设备 ${dev.name}`}
                  class="rounded-md border border-border bg-panel p-1.5 text-ink-subtle hover:border-danger/40 hover:text-danger disabled:opacity-45 cursor-pointer"
                >
                  <Trash2 size={12.5} />
                </button>
              </div>
            </div>

            <div class="space-y-1">
              <div class="flex items-baseline justify-between gap-2">
                <span
                  class="inline-flex items-center gap-1 font-mono text-[20px] font-bold tabular-nums {tone.text}"
                  title={dev.isApproximate ? '固件按档位或电压曲线估算电量' : '精确电量百分比'}
                >
                  {#if isCharging}
                    <BatteryCharging size={17} />
                  {:else if dev.isLow}
                    <BatteryLow size={17} />
                  {/if}
                  {#if dev.isApproximate}<span class="text-[13px] font-medium opacity-75">~</span>{/if}{pct}%
                </span>
                <span class="shrink-0 rounded-full px-2 py-0.5 text-[10px] font-medium {spill.cls}">
                  {spill.label}
                </span>
              </div>
              <div class="h-2 overflow-hidden rounded-full bg-border">
                <div
                  class="h-full rounded-full transition-all duration-300 {tone.bar}"
                  style="width: {Math.max(2, Math.min(100, pct))}%"
                ></div>
              </div>
            </div>

            <div class="flex items-center justify-between gap-2 text-[10.5px] text-ink-subtle">
              <span class="truncate" title={dev.batteryNote || (dev.lastConnected ? `上次读取 ${dev.lastConnected}` : '')}>
                {#if dev.batteryNote}
                  {dev.batteryNote}
                {:else if dev.lastConnected}
                  上次读取 {dev.lastConnected}
                {:else}
                  系统已缓存电量
                {/if}
              </span>
              <span class="shrink-0">
                {#if dev.ignored}
                  <span class="text-warn">已静默</span>
                {:else if isCharging}
                  <span class="text-ok">免打扰</span>
                {:else if dev.isLow && !dev.connected && cfg?.onlyConnected}
                  <span>离线不报</span>
                {:else if !isSimple && dev.protocol}
                  <span class="font-mono text-[9.5px] opacity-80">{dev.protocol}</span>
                {/if}
              </span>
            </div>
          </div>
        {/each}
      </div>
    {/if}

    <!-- Other discovered Bluetooth / USB / 2.4G devices without battery telemetry -->
    {#if filteredWithoutBattery.length > 0}
      <div class="rounded-lg border border-border bg-surface/35">
        <button
          type="button"
          onclick={() => (showNoBattery = !showNoBattery)}
          class="flex w-full flex-wrap items-center justify-between gap-2 px-3 py-2 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          <span class="inline-flex items-center gap-1.5">
            {#if showNoBattery}<ChevronDown size={13.5} />{:else}<ChevronRight size={13.5} />{/if}
            <span>其他已发现外设（{filteredWithoutBattery.length} 台未上报电量）</span>
          </span>
          <span class="text-[10.5px] text-ink-subtle">含未暴露电池服务的蓝牙设备与未收录私有协议的 2.4G / USB 外设</span>
        </button>
        {#if showNoBattery}
          <div class="grid gap-2 border-t border-border/60 p-3 sm:grid-cols-2 lg:grid-cols-3">
            {#each filteredWithoutBattery as dev (dev.id)}
              {@const tmeta = transportMeta(dev)}
              <div class="flex items-start justify-between gap-2 rounded-lg border border-border/70 bg-panel/70 px-3 py-2 text-[11.5px]">
                <div class="min-w-0 space-y-0.5">
                  <div class="flex items-center gap-1.5">
                    <span class="shrink-0 rounded px-1 font-mono text-[9px] {tmeta.cls}">{tmeta.label}</span>
                    <span class="truncate font-medium text-ink" title={dev.name}>{dev.name}</span>
                  </div>
                  <div class="truncate text-[10px] text-ink-subtle" title={dev.batteryNote || ''}>
                    {dev.batteryNote || `${kindLabel(dev.kind)}${dev.lastConnected ? ` · ${dev.lastConnected}` : ''}`}
                  </div>
                </div>
                <div class="flex shrink-0 flex-col items-end gap-1">
                  <div class="flex items-center gap-1">
                    <span class="rounded px-1.5 py-0.5 text-[10px] {dev.connected
                      ? 'bg-ok/15 text-ok'
                      : 'bg-surface text-ink-subtle'}">
                      {dev.connected ? '在线' : '离线'}
                    </span>
                    <button
                      type="button"
                      onclick={() => void hideDevice(dev)}
                      disabled={saving}
                      title="从列表隐藏（不影响系统配对，可在底部随时恢复）"
                      aria-label={`隐藏设备 ${dev.name}`}
                      class="rounded border border-border bg-surface p-1 text-ink-subtle hover:border-danger/40 hover:text-danger disabled:opacity-45 cursor-pointer"
                    >
                      <Trash2 size={10} />
                    </button>
                  </div>
                  {#if dev.vidPid}
                    <button
                      type="button"
                      onclick={() => void copyVidPid(dev)}
                      title="复制设备名与 VID:PID 以便反馈补充适配"
                      class="inline-flex items-center gap-0.5 rounded border border-border bg-surface px-1 py-[1px] font-mono text-[9px] text-ink-subtle hover:border-accent hover:text-accent cursor-pointer"
                    >
                      {#if copiedId === dev.id}
                        <Check size={9} class="text-ok" />
                      {:else}
                        <Copy size={9} />
                      {/if}
                      <span>{dev.vidPid}</span>
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}

    <!-- Hidden devices drawer (reversible, local-only hide + cache purge) -->
    {#if hiddenIds.length > 0}
      <div class="rounded-lg border border-border bg-surface/35">
        <div class="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
          <button
            type="button"
            onclick={() => (showHidden = !showHidden)}
            class="inline-flex items-center gap-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
          >
            {#if showHidden}<ChevronDown size={13.5} />{:else}<ChevronRight size={13.5} />{/if}
            <EyeOff size={12.5} class="text-ink-subtle" />
            <span>已隐藏设备（{hiddenIds.length} 台）</span>
          </button>
          <div class="flex items-center gap-2.5 text-[10.5px]">
            <span class="hidden text-ink-subtle sm:inline">已清本地缓存 · 不影响 Windows 系统配对</span>
            <button
              type="button"
              onclick={() => void restoreAllHidden()}
              disabled={saving}
              class="inline-flex items-center gap-1 rounded border border-border bg-panel px-2 py-0.5 text-[11px] text-ink-muted hover:border-accent hover:text-accent disabled:opacity-45 cursor-pointer"
            >
              <RotateCcw size={10.5} />
              <span>全部恢复</span>
            </button>
          </div>
        </div>
        {#if showHidden}
          <div class="grid gap-2 border-t border-border/60 p-3 sm:grid-cols-2 lg:grid-cols-3">
            {#each hiddenIds as hid (hid)}
              {@const hName = hiddenLabels[hid] || hid}
              <div class="flex items-center justify-between gap-2 rounded-lg border border-border/70 bg-panel/70 px-3 py-2 text-[11.5px]">
                <div class="min-w-0">
                  <div class="truncate font-medium text-ink" title={hName}>{hName}</div>
                  {#if !isSimple && hiddenLabels[hid]}
                    <div class="truncate font-mono text-[9.5px] text-ink-subtle" title={hid}>{hid}</div>
                  {/if}
                </div>
                <button
                  type="button"
                  onclick={() => void restoreHiddenDevice(hid)}
                  disabled={saving}
                  class="shrink-0 inline-flex items-center gap-1 rounded border border-border bg-surface px-2 py-0.5 text-[10.5px] text-ink-muted hover:border-accent hover:text-accent disabled:opacity-45 cursor-pointer"
                >
                  <RotateCcw size={10} />
                  <span>恢复</span>
                </button>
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
        暂无低电量触发记录。当电量回升至「阈值 + 10%」以上会自动重置防刷屏状态；充电中自动免打扰。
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
