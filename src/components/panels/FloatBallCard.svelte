<script lang="ts">
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    ChevronDown,
    ChevronRight,
    CircleDot,
    Eye,
    EyeOff,
    Globe,
    Info,
    Lock,
    Maximize2,
    MousePointerClick,
    Pin,
    RotateCcw,
    Sparkles,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { FloatBallConfig, FloatBallStatus } from '../../lib/types';

  let {
    isSimple = true,
    compact = false,
  }: {
    isSimple?: boolean;
    compact?: boolean;
  } = $props();

  let status = $state<FloatBallStatus | null>(null);
  let busy = $state(false);
  let expanded = $state(false);
  let unlisten: UnlistenFn | null = null;

  let cfg = $derived(status?.config ?? null);
  let tel = $derived(status?.telemetry ?? null);
  let showBody = $derived(!compact || expanded);

  let previewMode = $derived.by<'dark' | 'light' | 'bebop'>(() => {
    const t = cfg?.theme ?? 'auto';
    if (t === 'light' || t === 'dark' || t === 'bebop') return t;
    const appT = appStore.settings.theme;
    if (appT === 'light' || appT === 'dark' || appT === 'bebop') return appT;
    return typeof window !== 'undefined' && window.matchMedia?.('(prefers-color-scheme: light)').matches
      ? 'light'
      : 'dark';
  });
  let previewLight = $derived(previewMode === 'light');
  let previewBebop = $derived(previewMode === 'bebop');

  async function loadStatus() {
    if (!appStore.inTauri) return;
    try {
      status = await api.getFloatBallStatus();
      if (compact && status.config.enabled) {
        // Keep compact view tidy by default; user can expand anytime.
      }
    } catch (err) {
      appStore.pushToast('error', `读取悬浮球状态失败：${formatApiError(err)}`);
    }
  }

  async function patchConfig(patch: Partial<FloatBallConfig>, toastMsg?: string) {
    if (!cfg || busy || !appStore.inTauri) return;
    busy = true;
    try {
      const next: FloatBallConfig = { ...cfg, ...patch };
      status = await api.saveFloatBallConfig(next);
      if (toastMsg) appStore.pushToast('ok', toastMsg);
    } catch (err) {
      appStore.pushToast('error', `保存悬浮球设置失败：${formatApiError(err)}`);
    } finally {
      busy = false;
    }
  }

  async function resetPos() {
    if (busy || !appStore.inTauri) return;
    busy = true;
    try {
      status = await api.resetFloatBallPosition();
      appStore.pushToast('ok', '已重置悬浮球到主屏右下角');
    } catch (err) {
      appStore.pushToast('error', `重置位置失败：${formatApiError(err)}`);
    } finally {
      busy = false;
    }
  }

  onMount(async () => {
    await loadStatus();
    if (appStore.inTauri) {
      try {
        unlisten = await listen<FloatBallConfig>('windeck://float-ball-config', (ev) => {
          if (status) {
            const movedOrScaled =
              ev.payload.scalePercent !== status.config.scalePercent ||
              ev.payload.autoScale !== status.config.autoScale ||
              ev.payload.posX !== status.config.posX ||
              ev.payload.posY !== status.config.posY;
            status = {
              ...status,
              config: ev.payload,
              running: ev.payload.enabled,
            };
            if (movedOrScaled && ev.payload.enabled) {
              void loadStatus();
            }
          } else {
            void loadStatus();
          }
        });
      } catch {
        // Non-fatal in browser preview
      }
    }
  });

  onDestroy(() => {
    unlisten?.();
    unlisten = null;
  });

  let previewRam = $derived(appStore.memTick?.current.loadPercent ?? tel?.ramPercent ?? 46);
  let previewCpu = $derived(tel?.cpuPercent ?? 14);
  let previewTemp = $derived(
    cfg?.tempSource === 'gpu'
      ? (tel?.gpuTempC ?? null)
      : cfg?.tempSource === 'ssd'
        ? (tel?.ssdTempC ?? null)
        : (tel?.gpuTempC ?? tel?.ssdTempC ?? null),
  );
  let previewTempLabel = $derived(
    cfg?.tempSource === 'gpu'
      ? 'GPU'
      : cfg?.tempSource === 'ssd'
        ? 'SSD'
        : tel?.gpuTempC != null
          ? 'GPU'
          : tel?.ssdTempC != null
            ? 'SSD'
            : 'TEMP',
  );
  let previewIp = $derived.by(() => {
    const cn = appStore.ipTick?.snapshot.cnIp ?? tel?.cnIp ?? null;
    const pub = appStore.ipTick?.snapshot.publicIp ?? tel?.publicIp ?? null;
    const lan = appStore.ipTick?.snapshot.lanIp ?? tel?.lanIp ?? null;
    const raw =
      cfg?.ipDisplay === 'cn'
        ? cn
        : cfg?.ipDisplay === 'public'
          ? pub
          : cfg?.ipDisplay === 'lan'
            ? lan
            : (cn ?? pub ?? lan);
    if (!raw) return cfg?.ipDisplay === 'public' ? '104.28.14.9' : '223.104.14.9';
    if (cfg?.maskIp) {
      const p = raw.split('.');
      if (p.length === 4) return `${p[0]}.${p[1]}.*.${p[3]}`;
    }
    return raw;
  });
  let previewIpLabel = $derived.by(() => {
    const cn = appStore.ipTick?.snapshot.cnIp ?? tel?.cnIp ?? null;
    const pub = appStore.ipTick?.snapshot.publicIp ?? tel?.publicIp ?? null;
    const cnCc = appStore.ipTick?.snapshot.cnCountry ?? tel?.cnIpCountry;
    const pubCc = appStore.ipTick?.snapshot.publicCountry ?? tel?.publicIpCountry;
    const sameExit = Boolean(cn && pub && cn === pub);
    const lanIsTun = appStore.ipTick?.snapshot.lanIsTun ?? false;
    if (cfg?.ipDisplay === 'lan') return lanIsTun ? 'TUN' : 'LAN';
    if (cfg?.ipDisplay === 'cn') {
      return cnCc ? `直连 · ${cnCc}` : '直连 · CN';
    }
    if (cfg?.ipDisplay === 'public') {
      const prefix = sameExit ? '公网' : '代理';
      return pubCc ? `${prefix} · ${pubCc}` : prefix;
    }
    if (cn) return cnCc ? `直连 · ${cnCc}` : '直连 · CN';
    if (pub) {
      const prefix = sameExit ? '公网' : '代理';
      return pubCc ? `${prefix} · ${pubCc}` : prefix;
    }
    return lanIsTun ? 'TUN' : 'LAN';
  });
</script>

<section class="rounded-xl border border-border bg-panel {compact ? 'p-4' : 'p-5'} space-y-3.5">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div class="flex min-w-0 items-center gap-2.5">
      <div
        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border {cfg?.enabled
          ? 'border-accent/40 bg-accent-soft text-accent'
          : 'border-border bg-surface text-ink-muted'}"
      >
        <CircleDot size={16} />
      </div>
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <h3 class="text-[14px] font-semibold text-ink">桌面状态悬浮球</h3>
          <span
            class="rounded-full px-2 py-0.5 text-[10.5px] font-medium {cfg?.enabled
              ? 'bg-ok/15 text-ok'
              : 'bg-surface text-ink-subtle ring-1 ring-border'}"
          >
            {cfg?.enabled ? '已显示' : '未开启'}
          </span>
          {#if cfg?.clickThrough && cfg?.enabled}
            <span class="rounded-full bg-warn/15 px-2 py-0.5 text-[10.5px] font-medium text-warn">
              鼠标穿透中
            </span>
          {/if}
        </div>
        <p class="mt-0.5 text-[12px] text-ink-subtle">
          纯 Rust 原生毛玻璃分层窗口，关掉主窗口后仍可轻量常驻桌面，展示内存、CPU、实时温度与当前 IP。
        </p>
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-2">
      {#if compact}
        <button
          type="button"
          onclick={() => (expanded = !expanded)}
          class="flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          {#if expanded}
            <ChevronDown size={13} />
          {:else}
            <ChevronRight size={13} />
          {/if}
          <span>外观设置</span>
        </button>
      {/if}

      <button
        type="button"
        role="switch"
        aria-checked={cfg?.enabled ?? false}
        disabled={!cfg || busy}
        onclick={() =>
          void patchConfig(
            { enabled: !(cfg?.enabled ?? false) },
            cfg?.enabled ? '已隐藏桌面状态悬浮球' : '已开启桌面状态悬浮球（可自由拖拽，右键打开菜单）',
          )}
        class="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors disabled:opacity-50 cursor-pointer {cfg?.enabled
          ? 'bg-accent'
          : 'bg-border-strong'}"
        title={cfg?.enabled ? '点击隐藏悬浮球' : '点击显示悬浮球'}
      >
        <span
          class="inline-block h-4.5 w-4.5 rounded-full bg-white shadow-xs transition-transform {cfg?.enabled
            ? 'translate-x-[22px]'
            : 'translate-x-[3px]'}"
        ></span>
      </button>
    </div>
  </div>

  {#if showBody && cfg}
    <div class="space-y-3.5 border-t border-border pt-3.5">
      <!-- Live mini style selector cards -->
      <div class="grid gap-2.5 sm:grid-cols-2">
        <!-- Capsule style card -->
        <button
          type="button"
          disabled={busy}
          onclick={() => void patchConfig({ style: 'capsule' })}
          class="group flex flex-col gap-2.5 rounded-xl border p-3 text-left transition-all cursor-pointer {cfg.style === 'capsule'
            ? 'border-accent bg-accent-soft/40 ring-1 ring-accent/30'
            : 'border-border bg-surface/50 hover:border-border-strong'}"
        >
          <div class="flex w-full items-center justify-between">
            <span class="text-[12.5px] font-semibold text-ink">毛玻璃胶囊条（推荐）</span>
            <span class="text-[10.5px] text-ink-subtle">一目了然</span>
          </div>
          <div
            class="flex {cfg.showIp ? 'h-20' : 'h-16'} w-full items-center justify-center rounded-lg px-2 {previewBebop
              ? 'bg-[#0e0f12]'
              : previewLight
                ? 'bg-gradient-to-br from-slate-200 to-blue-100'
                : 'bg-gradient-to-br from-slate-900 via-slate-800 to-sky-950'}"
          >
            <div
              class="flex items-center gap-3 rounded-full px-3.5 py-1.5 shadow-lg {previewBebop
                ? 'border border-[#f2c12e]/55 bg-[#14161c]/95 text-[#f2efe9]'
                : previewLight
                  ? 'border border-slate-900/10 bg-white/92 text-slate-900'
                  : 'border border-sky-100/20 bg-slate-950/88 text-slate-50'}"
              style="opacity: {cfg.opacityPercent / 100}"
            >
              <div class="flex items-center gap-1.5">
                <span
                  class="h-4.5 w-4.5 rounded-full border-2 {previewBebop
                    ? 'border-[#f2c12e] shadow-[0_0_8px_rgba(242,193,46,0.45)]'
                    : 'border-sky-400/90 shadow-[0_0_8px_rgba(56,189,248,0.45)]'}"
                ></span>
                <div class="leading-tight">
                  <div class="font-mono text-[11px] font-bold tabular-nums">{previewRam}%</div>
                  <div class="text-[8px] opacity-60">RAM</div>
                </div>
              </div>
              <span class="h-5 w-px {previewLight ? 'bg-slate-900/12' : 'bg-white/12'}"></span>
              <div class="flex items-center gap-1.5">
                <span
                  class="h-4.5 w-4.5 rounded-full border-2 {previewBebop
                    ? 'border-[#1a9e96] shadow-[0_0_8px_rgba(26,158,150,0.45)]'
                    : 'border-violet-400/90 shadow-[0_0_8px_rgba(167,139,250,0.4)]'}"
                ></span>
                <div class="leading-tight">
                  <div class="font-mono text-[11px] font-bold tabular-nums">{previewCpu}%</div>
                  <div class="text-[8px] opacity-60">CPU</div>
                </div>
              </div>
              <span class="h-5 w-px {previewLight ? 'bg-slate-900/12' : 'bg-white/12'}"></span>
              <div class="flex items-center gap-1">
                <span
                  class="h-4 w-1.5 rounded-full {previewBebop
                    ? 'bg-gradient-to-t from-[#d92b5a] to-[#f2c12e] shadow-[0_0_8px_rgba(217,43,90,0.45)]'
                    : 'bg-gradient-to-t from-emerald-400 to-teal-300 shadow-[0_0_8px_rgba(52,211,153,0.5)]'}"
                ></span>
                <div class="leading-tight">
                  <div class="font-mono text-[11px] font-bold tabular-nums">
                    {previewTemp !== null ? `${previewTemp}°` : '—°'}
                  </div>
                  <div class="text-[8px] font-semibold {previewBebop ? 'text-[#1a9e96]' : 'text-emerald-400'}">{previewTempLabel}</div>
                </div>
              </div>
              {#if cfg.showIp}
                <span class="h-5 w-px {previewLight ? 'bg-slate-900/12' : 'bg-white/12'}"></span>
                <div class="leading-tight">
                  <div class="font-mono text-[9.5px] font-bold tabular-nums">{previewIp}</div>
                  <div class="flex items-center gap-1 text-[7.5px] font-semibold {previewBebop ? 'text-[#2cc7bd]' : 'text-sky-400'}">
                    <span class="h-1.5 w-1.5 rounded-full {previewBebop ? 'bg-[#1a9e96]' : 'bg-sky-400'}"></span>
                    <span>{previewIpLabel}</span>
                  </div>
                </div>
              {/if}
            </div>
          </div>
        </button>

        <!-- Orb style card -->
        <button
          type="button"
          disabled={busy}
          onclick={() => void patchConfig({ style: 'orb' })}
          class="group flex flex-col gap-2.5 rounded-xl border p-3 text-left transition-all cursor-pointer {cfg.style === 'orb'
            ? 'border-accent bg-accent-soft/40 ring-1 ring-accent/30'
            : 'border-border bg-surface/50 hover:border-border-strong'}"
        >
          <div class="flex w-full items-center justify-between">
            <span class="text-[12.5px] font-semibold text-ink">双环发光圆球</span>
            <span class="text-[10.5px] text-ink-subtle">极简省空间</span>
          </div>
          <div
            class="flex {cfg.showIp ? 'h-20' : 'h-16'} w-full flex-col items-center justify-center gap-1 rounded-lg {previewBebop
              ? 'bg-[#0e0f12]'
              : previewLight
                ? 'bg-gradient-to-br from-slate-200 to-blue-100'
                : 'bg-gradient-to-br from-slate-900 via-slate-800 to-sky-950'}"
          >
            <div
              class="flex h-12 w-12 flex-col items-center justify-center rounded-full border-2 shadow-[0_6px_18px_rgba(0,0,0,0.4)] ring-2 ring-inset {previewBebop
                ? 'border-[#f2c12e] ring-[#1a9e96]/80 bg-[#14161c]/95 text-[#f2efe9]'
                : previewLight
                  ? 'border-sky-400/85 ring-violet-400/55 bg-white/94 text-slate-900'
                  : 'border-sky-400/85 ring-violet-400/55 bg-slate-950/90 text-slate-50'}"
              style="opacity: {cfg.opacityPercent / 100}"
            >
              <span class="text-[6px] font-semibold opacity-60">RAM</span>
              <span class="font-mono text-[11px] font-bold leading-none tabular-nums">{previewRam}%</span>
              <span class="mt-0.5 font-mono text-[7px] font-semibold tabular-nums {previewBebop ? 'text-[#f2c12e]' : 'text-emerald-400'}">
                {previewTemp !== null ? `${previewTemp}°` : `C${previewCpu}`}
              </span>
            </div>
            {#if cfg.showIp}
              <div
                class="flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-[8px] font-bold tabular-nums shadow {previewBebop
                  ? 'border border-[#f2c12e]/50 bg-[#14161c]/95 text-[#f2efe9]'
                  : previewLight
                    ? 'border border-slate-900/12 bg-white/94 text-slate-900'
                    : 'border border-sky-100/20 bg-slate-950/90 text-slate-50'}"
                style="opacity: {cfg.opacityPercent / 100}"
              >
                <span class="h-1.5 w-1.5 rounded-full {previewBebop ? 'bg-[#1a9e96]' : 'bg-sky-400'}"></span>
                <span>{previewIp}</span>
              </div>
            {/if}
          </div>
        </button>
      </div>

      <!-- Theme & Temp Source -->
      <div class="grid gap-3 sm:grid-cols-2">
        <div class="space-y-1.5">
          <div class="text-[11.5px] font-medium text-ink-muted">玻璃外观</div>
          <div class="flex flex-wrap gap-1.5">
            {#each [
              { id: 'auto', label: '跟随应用' },
              { id: 'dark', label: '曜石深色' },
              { id: 'light', label: '云雾浅色' },
              { id: 'bebop', label: '星际牛仔' },
            ] as opt}
              <button
                type="button"
                disabled={busy}
                onclick={() => void patchConfig({ theme: opt.id })}
                class="rounded-lg border px-2.5 py-1 text-[12px] cursor-pointer {cfg.theme === opt.id
                  ? 'border-accent bg-accent-soft font-medium text-accent'
                  : 'border-border bg-surface text-ink-muted hover:text-ink'}"
              >
                {opt.label}
              </button>
            {/each}
          </div>
        </div>

        <div class="space-y-1.5">
          <div class="text-[11.5px] font-medium text-ink-muted">温度显示来源</div>
          <div class="flex flex-wrap gap-1.5">
            {#each [
              { id: 'auto', label: '自动（优先 GPU）' },
              { id: 'gpu', label: `GPU${tel?.gpuTempC != null ? ` ${tel.gpuTempC}°` : ''}` },
              { id: 'ssd', label: `SSD${tel?.ssdTempC != null ? ` ${tel.ssdTempC}°` : ''}` },
            ] as opt}
              <button
                type="button"
                disabled={busy}
                onclick={() => void patchConfig({ tempSource: opt.id })}
                class="rounded-lg border px-2.5 py-1 text-[12px] cursor-pointer {cfg.tempSource === opt.id
                  ? 'border-accent bg-accent-soft font-medium text-accent'
                  : 'border-border bg-surface text-ink-muted hover:text-ink'}"
              >
                {opt.label}
              </button>
            {/each}
          </div>
        </div>
      </div>

      <!-- Adaptive monitor scaling & size multiplier (visible in both Simple & Expert modes) -->
      <div class="space-y-2.5 rounded-lg border border-border bg-surface/45 px-3 py-2.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex flex-wrap items-center gap-2">
            <span class="flex items-center gap-1.5 text-[12px] font-medium text-ink-muted">
              <Maximize2 size={12.5} class="text-accent" />
              <span>尺寸与大屏自适应</span>
            </span>
            <button
              type="button"
              disabled={busy}
              onclick={() =>
                void patchConfig(
                  { autoScale: !(cfg.autoScale ?? true) },
                  cfg.autoScale ? '已关闭分辨率自动放大（仅跟随 Windows DPI）' : '已开启多屏分辨率 + DPI 自动适配',
                )}
              class="rounded-md border px-2 py-0.5 text-[11px] cursor-pointer {(cfg.autoScale ?? true)
                ? 'border-accent/45 bg-accent-soft font-medium text-accent'
                : 'border-border bg-panel text-ink-muted hover:text-ink'}"
              title="跨 1080p / 2K / 4K 多屏拖拽时自动按屏幕分辨率与 DPI 保持一致视觉比例"
            >
              {(cfg.autoScale ?? true) ? '自动适配已开' : '仅随系统 DPI'}
            </button>
          </div>
          <div class="font-mono text-[11px] text-ink-subtle tabular-nums">
            倍率 <span class="font-semibold text-ink">{cfg.scalePercent ?? 100}%</span>
            {#if tel?.effectiveScalePercent}
              · 当前屏实际 <span class="font-semibold text-accent">{(tel.effectiveScalePercent / 100).toFixed(2)}×</span>
            {/if}
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2.5">
          <div class="flex flex-wrap items-center gap-1">
            {#each [
              { pct: 85, label: '小 85%' },
              { pct: 100, label: '标准 100%' },
              { pct: 125, label: '大 125%' },
              { pct: 150, label: '特大 150%' },
              { pct: 180, label: '超大 180%' },
            ] as opt}
              <button
                type="button"
                disabled={busy}
                onclick={() => void patchConfig({ scalePercent: opt.pct })}
                class="rounded-md border px-2 py-1 font-mono text-[11px] cursor-pointer {(cfg.scalePercent ?? 100) === opt.pct
                  ? 'border-accent bg-accent-soft font-semibold text-accent'
                  : 'border-border bg-panel text-ink-muted hover:text-ink'}"
              >
                {opt.label}
              </button>
            {/each}
          </div>
          <input
            type="range"
            min="75"
            max="200"
            step="5"
            value={cfg.scalePercent ?? 100}
            disabled={busy}
            onchange={(e) => void patchConfig({ scalePercent: Number(e.currentTarget.value) })}
            class="min-w-[120px] flex-1 accent-accent cursor-pointer"
            title="全矢量 SDF + GDI+ 实时渲染，任意放大均清晰无模糊（也可悬停悬浮球按 Ctrl + 滚轮微调）"
          />
        </div>
        <p class="text-[11px] text-ink-subtle">
          全矢量实时渲染，放大不糊；拖到 4K / 2K / 1080p 不同显示器会自动平滑切换尺寸，悬停时也可用 <code class="font-mono">Ctrl + 滚轮</code> 或右键菜单微调。
        </p>
      </div>

      <!-- Live IP slot controls -->
      <div class="flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-border bg-surface/45 px-3 py-2.5">
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={busy}
            onclick={() => void patchConfig({ showIp: !cfg.showIp })}
            class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[12px] cursor-pointer {cfg.showIp
              ? 'border-accent/45 bg-accent-soft font-medium text-accent'
              : 'border-border bg-panel text-ink-muted hover:text-ink'}"
          >
            <Globe size={12.5} />
            <span>{cfg.showIp ? '已显示实时 IP' : '显示实时 IP'}</span>
          </button>

          {#if cfg.showIp}
            <div class="flex flex-wrap items-center gap-1">
              {#each [
                { id: 'auto', label: '自动（优先直连）' },
                { id: 'cn', label: '国内直连' },
                { id: 'public', label: '海外 / 代理' },
                { id: 'lan', label: '物理局域网' },
              ] as opt}
                <button
                  type="button"
                  disabled={busy}
                  onclick={() => void patchConfig({ ipDisplay: opt.id })}
                  class="rounded-md border px-2 py-1 text-[11.5px] cursor-pointer {cfg.ipDisplay === opt.id
                    ? 'border-accent bg-accent-soft font-medium text-accent'
                    : 'border-border bg-panel text-ink-muted hover:text-ink'}"
                >
                  {opt.label}
                </button>
              {/each}
            </div>

            <button
              type="button"
              disabled={busy}
              onclick={() => void patchConfig({ maskIp: !cfg.maskIp })}
              title="隐藏中间段 IP 便于录屏/截图"
              class="flex items-center gap-1 rounded-md border px-2 py-1 text-[11.5px] cursor-pointer {cfg.maskIp
                ? 'border-accent/45 bg-accent-soft text-accent'
                : 'border-border bg-panel text-ink-muted hover:text-ink'}"
            >
              {#if cfg.maskIp}
                <EyeOff size={12} />
                <span>已打码</span>
              {:else}
                <Eye size={12} />
                <span>隐私打码</span>
              {/if}
            </button>
          {/if}
        </div>

        <button
          type="button"
          onclick={() => appStore.navigate('network', 'ip')}
          class="text-[11.5px] font-medium text-accent hover:underline cursor-pointer"
        >
          配置 IP 变更监控与提醒 →
        </button>
      </div>

      {#if !isSimple}
        <!-- Expert fine controls -->
        <div class="grid gap-3 sm:grid-cols-3">
          <div class="space-y-1.5">
            <div class="flex items-center justify-between text-[11.5px] text-ink-muted">
              <span>整体透明度</span>
              <span class="font-mono text-ink">{cfg.opacityPercent}%</span>
            </div>
            <input
              type="range"
              min="60"
              max="100"
              step="2"
              value={cfg.opacityPercent}
              onchange={(e) =>
                void patchConfig({ opacityPercent: Number(e.currentTarget.value) })}
              class="w-full accent-accent cursor-pointer"
            />
          </div>

          <div class="space-y-1.5">
            <div class="text-[11.5px] text-ink-muted">刷新频率</div>
            <div class="flex flex-wrap gap-1">
              {#each [1, 2, 3, 5] as sec}
                <button
                  type="button"
                  disabled={busy}
                  onclick={() => void patchConfig({ intervalSecs: sec })}
                  class="rounded-md border px-2 py-1 font-mono text-[11.5px] cursor-pointer {cfg.intervalSecs === sec
                    ? 'border-accent bg-accent-soft font-medium text-accent'
                    : 'border-border bg-surface text-ink-muted hover:text-ink'}"
                >
                  {sec}s
                </button>
              {/each}
            </div>
          </div>

          <div class="space-y-1.5">
            <div class="text-[11.5px] text-ink-muted">双击悬浮球动作</div>
            <select
              value={cfg.doubleClickAction}
              disabled={busy}
              onchange={(e) =>
                void patchConfig({ doubleClickAction: e.currentTarget.value })}
              class="w-full rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink outline-none focus:border-accent"
            >
              <option value="open_memory">打开内存实时监控</option>
              <option value="open_ip">打开 IP 变更监控</option>
              <option value="trim_memory">一键整理内存（工作集）</option>
              <option value="open_overview">打开系统总览</option>
            </select>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={busy}
            onclick={() => void patchConfig({ alwaysOnTop: !cfg.alwaysOnTop })}
            class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.alwaysOnTop
              ? 'border-accent/45 bg-accent-soft text-accent'
              : 'border-border bg-surface text-ink-muted'}"
          >
            <Pin size={12.5} />
            <span>始终置顶</span>
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={() => void patchConfig({ snapToEdge: !cfg.snapToEdge })}
            class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.snapToEdge
              ? 'border-accent/45 bg-accent-soft text-accent'
              : 'border-border bg-surface text-ink-muted'}"
          >
            <Sparkles size={12.5} />
            <span>贴边磁吸</span>
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={() => void patchConfig({ locked: !cfg.locked })}
            class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.locked
              ? 'border-accent/45 bg-accent-soft text-accent'
              : 'border-border bg-surface text-ink-muted'}"
          >
            <Lock size={12.5} />
            <span>锁定位置</span>
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={() =>
              void patchConfig(
                { clickThrough: !cfg.clickThrough },
                cfg.clickThrough
                  ? '已关闭悬浮球鼠标穿透'
                  : '已开启鼠标穿透（可随时在此或右键系统托盘一键解除）',
              )}
            class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] cursor-pointer {cfg.clickThrough
              ? 'border-warn/50 bg-warn/15 text-warn'
              : 'border-border bg-surface text-ink-muted'}"
          >
            <MousePointerClick size={12.5} />
            <span>鼠标穿透</span>
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={() => void resetPos()}
            class="ml-auto flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
          >
            <RotateCcw size={12.5} />
            <span>重置位置</span>
          </button>
        </div>
      {:else}
        <div class="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-ink-subtle">
          <span>左键拖跨多屏自动缩放 · Ctrl+滚轮调大小 · 双击打开内存监控 · 右键切换 IP/样式</span>
          <button
            type="button"
            disabled={busy}
            onclick={() => void resetPos()}
            class="flex items-center gap-1 rounded-md border border-border bg-surface px-2 py-1 text-[11.5px] text-ink-muted hover:text-ink cursor-pointer"
          >
            <RotateCcw size={11.5} />
            <span>重置位置</span>
          </button>
        </div>
      {/if}

      <!-- Honest temperature sensor disclosure -->
      <div class="flex items-start gap-2 rounded-lg border border-border bg-surface/45 px-3 py-2 text-[11.5px] text-ink-subtle">
        <Info size={13.5} class="mt-0.5 shrink-0 text-ink-muted" />
        <div class="space-y-0.5">
          <div class="flex flex-wrap items-center gap-x-3 gap-y-0.5 font-mono text-[11px] text-ink-muted">
            <span>
              GPU (NVML)：{status?.nvmlAvailable && tel?.gpuTempC != null
                ? `${tel.gpuTempC}°C${tel.gpuName ? ` · ${tel.gpuName}` : ''}`
                : '未检测到 NVIDIA NVML'}
            </span>
            <span>
              SSD (NVMe)：{status?.nvmeTempAvailable && tel?.ssdTempC != null
                ? `${tel.ssdTempC}°C`
                : '未检测到 NVMe 温度'}
            </span>
          </div>
          <p>{status?.cpuTempNote}</p>
        </div>
      </div>
    </div>
  {/if}
</section>
