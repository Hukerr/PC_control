<script lang="ts">
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    CircleDot,
    Coffee,
    Minimize2,
    Power,
    Volume2,
    Zap,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../lib/api';
  import { getModuleMeta, MODULES } from '../lib/catalog';
  import { formatBytes } from '../lib/format';
  import { appStore } from '../lib/stores/app.svelte';
  import type { FloatBallConfig } from '../lib/types';

  let trimming = $state(false);
  let fbEnabled = $state(false);
  let fbBusy = $state(false);
  let unlistenFb: UnlistenFn | null = null;

  let modIdx = $derived(
    Math.max(1, MODULES.findIndex((m) => m.id === appStore.activeRoute) + 1),
  );
  let modCode = $derived(String(modIdx).padStart(2, '0'));
  let currentMod = $derived(getModuleMeta(appStore.activeRoute));

  let ramPct = $derived(
    appStore.memTick?.current.loadPercent ?? appStore.overview?.memoryLoadPercent ?? 0,
  );
  let ramUsed = $derived(
    appStore.memTick?.current.usedBytes ?? appStore.overview?.memoryUsedBytes ?? 0,
  );
  let ramTotal = $derived(
    appStore.memTick?.current.totalBytes ?? appStore.overview?.memoryTotalBytes ?? 0,
  );
  let isLive = $derived(!!appStore.memTick?.monitorEnabled || !!appStore.busyLabel);
  let awakeActive = $derived(
    appStore.overview ? appStore.overview.keepAwakeMode !== 'off' : false,
  );

  async function quickTrim() {
    if (!appStore.inTauri || trimming) return;
    trimming = true;
    try {
      const res = await api.executeAction('hardware.memory.optimize', { mode: 'working_set' });
      appStore.pushToast('ok', res.message);
      void appStore.refreshOverview(true);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      trimming = false;
    }
  }

  async function toggleFloatBall() {
    if (!appStore.inTauri || fbBusy) return;
    fbBusy = true;
    try {
      const st = await api.getFloatBallStatus();
      const updated = await api.saveFloatBallConfig({
        ...st.config,
        enabled: !st.config.enabled,
      });
      fbEnabled = updated.config.enabled;
      appStore.pushToast(
        'ok',
        fbEnabled ? '已开启桌面状态悬浮球' : '已隐藏桌面状态悬浮球',
      );
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      fbBusy = false;
    }
  }

  onMount(async () => {
    if (!appStore.inTauri) return;
    try {
      const st = await api.getFloatBallStatus();
      fbEnabled = st.config.enabled;
      unlistenFb = await listen<FloatBallConfig>('windeck://float-ball-config', (ev) => {
        fbEnabled = ev.payload.enabled;
      });
    } catch {
      // Non-fatal
    }
  });

  onDestroy(() => {
    unlistenFb?.();
    unlistenFb = null;
  });
</script>

<!-- Solid Cadmium-Yellow / Pure-Black Hi-Fi System Console Deck (Cowboy Bebop theme only) -->
<footer
  class="relative flex h-12 shrink-0 flex-col bg-[#f2c12e] text-[#0e0f12] select-none border-t border-[#0e0f12]"
  aria-label="Hi-Fi 系统状态控制栏"
>
  <!-- Full-width live physical RAM progress hairline along top edge -->
  <div
    class="relative h-[3px] w-full overflow-hidden bg-[#0e0f12]"
    title={`物理内存实时占用 ${ramPct}%`}
  >
    <div
      class="h-full transition-[width] duration-300"
      style="width: {Math.min(100, Math.max(2, ramPct))}%; background-color: {ramPct >= 85
        ? '#d92b5a'
        : ramPct >= 70
          ? '#f2c12e'
          : '#1a9e96'};"
    ></div>
  </div>

  <div class="flex flex-1 items-center justify-between gap-3 px-4 overflow-hidden">
    <!-- Left: Active Session tag + micro EQ meter + real RAM telemetry -->
    <div class="flex min-w-0 items-center gap-3">
      <div class="flex items-center gap-2">
        <span class="rounded-[3px] bg-[#0e0f12] px-1.5 py-0.5 font-mono text-[10px] font-bold tracking-wider text-[#f2c12e] tabular-nums">
          SESSION {modCode}
        </span>
        <span class="hidden truncate text-[12.5px] font-bold tracking-tight text-[#0e0f12] sm:inline">
          {currentMod.label}
        </span>
      </div>

      <span class="h-4 w-px bg-[#0e0f12]/25"></span>

      <button
        type="button"
        onclick={() => appStore.navigate('hardware', 'memory')}
        class="flex items-center gap-2 rounded-[3px] px-1.5 py-0.5 hover:bg-[#0e0f12]/10 cursor-pointer"
        title="点击进入持续内存监控与自动释放守护"
      >
        <span class="flex h-3 items-end gap-[2px]" aria-hidden="true">
          <span
            class="bebop-eq-bar bg-[#0e0f12] {isLive ? '' : 'bebop-eq-idle'}"
            style={isLive ? '' : 'transform: scaleY(0.42)'}
          ></span>
          <span
            class="bebop-eq-bar bebop-eq-bar-2 bg-[#0e0f12] {isLive ? '' : 'bebop-eq-idle'}"
            style={isLive ? '' : `transform: scaleY(${Math.max(0.28, ramPct / 100)})`}
          ></span>
          <span
            class="bebop-eq-bar bebop-eq-bar-3 bg-[#0e0f12] {isLive ? '' : 'bebop-eq-idle'}"
            style={isLive ? '' : 'transform: scaleY(0.58)'}
          ></span>
        </span>
        <span class="font-mono text-[11.5px] font-bold tabular-nums text-[#0e0f12]">
          RAM {ramPct}%
        </span>
        {#if ramTotal > 0}
          <span class="hidden font-mono text-[10.5px] font-medium tabular-nums text-[#0e0f12]/72 lg:inline">
            {formatBytes(ramUsed)} / {formatBytes(ramTotal)}
          </span>
        {/if}
      </button>
    </div>

    <!-- Center: Direct real WinDeck deck switches -->
    <div class="flex shrink-0 items-center gap-1.5">
      <button
        type="button"
        disabled={!appStore.inTauri || trimming}
        onclick={() => void quickTrim()}
        class="flex items-center gap-1 rounded-[3px] bg-[#0e0f12] px-2.5 py-1 text-[11px] font-bold text-[#f2c12e] hover:bg-[#191b22] disabled:opacity-50 cursor-pointer"
        title="温和整理进程工作集（零 UAC，遵守排除白名单）"
      >
        <Zap size={12} />
        <span>{trimming ? '整理中…' : '释放内存'}</span>
      </button>

      <button
        type="button"
        disabled={!appStore.inTauri || fbBusy}
        onclick={() => void toggleFloatBall()}
        class="hidden items-center gap-1 rounded-[3px] border border-[#0e0f12]/35 px-2 py-1 text-[11px] font-semibold transition-colors disabled:opacity-50 cursor-pointer md:flex {fbEnabled
          ? 'bg-[#1a9e96] border-[#0e0f12] text-[#f2efe9]'
          : 'bg-[#0e0f12]/8 text-[#0e0f12] hover:bg-[#0e0f12]/16'}"
        title="一键显示 / 隐藏桌面毛玻璃状态悬浮球"
      >
        <CircleDot size={12} />
        <span>{fbEnabled ? '悬浮球 ON' : '悬浮球'}</span>
      </button>

      <button
        type="button"
        onclick={() => appStore.navigate('display')}
        class="hidden items-center gap-1 rounded-[3px] border border-[#0e0f12]/35 bg-[#0e0f12]/8 px-2 py-1 text-[11px] font-semibold text-[#0e0f12] hover:bg-[#0e0f12]/16 cursor-pointer xl:flex"
        title="快速切换显示布局与 WASAPI 音频输出设备"
      >
        <Volume2 size={12} />
        <span>显示 / WASAPI</span>
      </button>

      <button
        type="button"
        disabled={!appStore.inTauri}
        onclick={() => appStore.setKeepAwake(awakeActive ? 'off' : 'system_only')}
        class="hidden items-center gap-1 rounded-[3px] border border-[#0e0f12]/35 px-2 py-1 text-[11px] font-semibold disabled:opacity-50 cursor-pointer lg:flex {awakeActive
          ? 'bg-[#d92b5a] border-[#0e0f12] text-[#f2efe9]'
          : 'bg-[#0e0f12]/8 text-[#0e0f12] hover:bg-[#0e0f12]/16'}"
        title="切换临时防休眠"
      >
        <Coffee size={12} />
        <span>{awakeActive ? '常醒 ON' : '防休眠'}</span>
      </button>
    </div>

    <!-- Right: Sampling-teal host badge + magenta version badge + tray/exit -->
    <div class="flex shrink-0 items-center gap-1.5">
      <span
        class="hidden rounded-[3px] bg-[#1a9e96] px-1.5 py-0.5 font-mono text-[10px] font-bold text-[#f2efe9] tabular-nums sm:inline"
        title="当前 Rust 主进程工作集"
      >
        HOST {appStore.overview ? formatBytes(appStore.overview.appWorkingSetBytes) : '—'}
      </span>
      <span
        class="hidden rounded-[3px] bg-[#d92b5a] px-1.5 py-0.5 font-mono text-[10px] font-bold text-[#f2efe9] tabular-nums md:inline"
      >
        {appStore.lastUpdateCheck?.hasUpdate ? 'NEW' : `v${appStore.overview?.appVersion ?? '0.1.11'}`}
      </span>
      <button
        type="button"
        disabled={!appStore.inTauri}
        onclick={() => appStore.minimizeToTrayOnly()}
        class="flex items-center gap-1 rounded-[3px] border border-[#0e0f12]/40 bg-[#0e0f12]/10 px-2 py-1 text-[11px] font-semibold text-[#0e0f12] hover:bg-[#0e0f12] hover:text-[#f2c12e] disabled:opacity-50 cursor-pointer"
        title="销毁 WebView2 窗口并转入纯托盘常驻"
      >
        <Minimize2 size={12} />
        <span class="hidden sm:inline">纯托盘</span>
      </button>
      <button
        type="button"
        disabled={!appStore.inTauri}
        onclick={() => appStore.quitApp()}
        class="flex items-center justify-center rounded-[3px] border border-[#0e0f12]/40 bg-[#0e0f12]/10 p-1 text-[#0e0f12] hover:bg-[#d92b5a] hover:border-[#0e0f12] hover:text-[#f2efe9] disabled:opacity-50 cursor-pointer"
        title="完全退出 WinDeck"
      >
        <Power size={12.5} />
      </button>
    </div>
  </div>
</footer>
