<script lang="ts">
  import {
    ExternalLink,
    Eye,
    Monitor,
    MonitorOff,
    Power,
    ScanEye,
    Sparkles,
    Star,
  } from 'lucide-svelte';
  import type { MonitorInfo } from '../../lib/types';

  interface Props {
    monitors: MonitorInfo[];
    selectedKey: string | null;
    isSimple: boolean;
    busy: boolean;
    identifying: boolean;
    onSelect: (key: string) => void;
    onIdentifyAll: () => void;
    onIdentifyOne: (m: MonitorInfo) => void;
    onToggleMonitor: (m: MonitorInfo, enable: boolean) => void;
    onSetPrimary: (m: MonitorInfo) => void;
    onOpenWindowsDisplay: () => void;
  }

  let {
    monitors,
    selectedKey,
    isSimple,
    busy,
    identifying,
    onSelect,
    onIdentifyAll,
    onIdentifyOne,
    onToggleMonitor,
    onSetPrimary,
    onOpenWindowsDisplay,
  }: Props = $props();

  let activeMonitors = $derived(monitors.filter((m) => m.attached));
  let disabledMonitors = $derived(monitors.filter((m) => !m.attached));
  let selectedMonitor = $derived(
    monitors.find((m) => m.monitorKey === selectedKey) ?? activeMonitors[0] ?? null,
  );

  // Merge cloned monitors sharing identical desktop geometry into a single tile (`1 | 2`).
  interface LayoutTile {
    key: string;
    members: MonitorInfo[];
    lead: MonitorInfo;
    badgeText: string;
    x: number;
    y: number;
    w: number;
    h: number;
    isPrimary: boolean;
    isSelected: boolean;
  }

  const CANVAS_W = 860;
  const CANVAS_H = 264;
  const PAD_X = 36;
  const PAD_Y = 24;

  let tiles = $derived.by<LayoutTile[]>(() => {
    const groups: MonitorInfo[][] = [];
    for (const m of activeMonitors) {
      const mw = Math.max(m.width || 1920, 640);
      const mh = Math.max(m.height || 1080, 480);
      const existing = groups.find((g) => {
        const g0 = g[0];
        const gw = Math.max(g0.width || 1920, 640);
        const gh = Math.max(g0.height || 1080, 480);
        return (
          g0.posX === m.posX &&
          g0.posY === m.posY &&
          gw === mw &&
          gh === mh
        );
      });
      if (existing) {
        existing.push(m);
      } else {
        groups.push([m]);
      }
    }

    if (groups.length === 0) return [];

    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const g of groups) {
      const m = g[0];
      const w = Math.max(m.width || 1920, 640);
      const h = Math.max(m.height || 1080, 480);
      minX = Math.min(minX, m.posX);
      minY = Math.min(minY, m.posY);
      maxX = Math.max(maxX, m.posX + w);
      maxY = Math.max(maxY, m.posY + h);
    }

    const spanW = Math.max(maxX - minX, 1);
    const spanH = Math.max(maxY - minY, 1);
    const availW = CANVAS_W - PAD_X * 2;
    const availH = CANVAS_H - PAD_Y * 2;
    const scale = Math.min(availW / spanW, availH / spanH);

    const drawW = spanW * scale;
    const drawH = spanH * scale;
    const offsetX = (CANVAS_W - drawW) / 2;
    const offsetY = (CANVAS_H - drawH) / 2;
    const gap = groups.length > 1 ? 3 : 0;

    return groups.map((members) => {
      const lead = members.find((m) => m.isPrimary) ?? members[0];
      const rw = Math.max(lead.width || 1920, 640);
      const rh = Math.max(lead.height || 1080, 480);
      const rawX = offsetX + (lead.posX - minX) * scale;
      const rawY = offsetY + (lead.posY - minY) * scale;
      const rawW = rw * scale;
      const rawH = rh * scale;
      return {
        key: lead.monitorKey,
        members,
        lead,
        badgeText: members.map((m) => String(m.displayNumber)).join(' | '),
        x: rawX + gap / 2,
        y: rawY + gap / 2,
        w: Math.max(rawW - gap, 32),
        h: Math.max(rawH - gap, 26),
        isPrimary: members.some((m) => m.isPrimary),
        isSelected: members.some((m) => m.monitorKey === selectedMonitor?.monitorKey),
      };
    });
  });

  function compactRes(m: MonitorInfo): string {
    if (!m.width || !m.height) return '';
    const hz = m.refreshHz > 0 ? ` ${m.refreshHz}Hz` : '';
    if (m.width === 3840 && m.height === 2160) return `4K${hz}`;
    if (m.width === 2560 && m.height === 1440) return `2K${hz}`;
    if (m.width === 1920 && m.height === 1080) return `1080p${hz}`;
    return `${m.width}×${m.height}${hz}`;
  }
</script>

<section class="rounded-xl border border-border bg-panel p-5 space-y-3.5">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="space-y-0.5">
      <div class="flex flex-wrap items-center gap-2">
        <Monitor size={16} class="text-accent" />
        <h3 class="text-[14.5px] font-semibold text-ink">当前屏幕分布与标识</h3>
        <span class="rounded-full bg-accent-soft px-2 py-0.5 text-[10.5px] font-medium text-accent">
          亮屏 {activeMonitors.length} 块{#if disabledMonitors.length > 0} · 已关闭 {disabledMonitors.length} 块{/if}
        </span>
      </div>
      <p class="text-[12px] text-ink-subtle">
        {#if isSimple}
          点击右下角「标识」会在每块实体屏幕左下角同步弹出对应大号数字和型号（3 秒自动消失）；双击任意方块可单独点亮该屏标识。
        {:else}
          按 CCD 物理桌面坐标等比例绘制；标识编号按「主屏 = 1，其余自左向右/自上而下」与下方卡片严格一致（不依赖易变的 GDI 序号）。
        {/if}
      </p>
    </div>
    <button
      type="button"
      onclick={onOpenWindowsDisplay}
      class="inline-flex items-center gap-1 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 text-[11.5px] font-medium text-ink-muted hover:border-accent/50 hover:text-ink cursor-pointer"
      title="在 Windows 系统屏幕设置中自由拖动显示器相对位置，调好后回到这里点刷新再保存存档"
    >
      <span>拖动排列位置</span><ExternalLink size={11.5} />
    </button>
  </div>

  <!-- Proportional 2D Monitor Canvas (inspired by Windows 11 Settings -> 屏幕) -->
  <div
    class="relative overflow-hidden rounded-xl border border-border-strong/80 bg-[#0d1118] px-3 pt-3 pb-3"
    style="background-image: radial-gradient(rgba(148, 163, 184, 0.14) 1px, transparent 1px); background-size: 18px 18px;"
  >
    {#if activeMonitors.length === 0}
      <div class="flex h-48 items-center justify-center text-[13px] text-ink-subtle">
        未检测到活跃显示器
      </div>
    {:else}
      <div class="mx-auto w-full max-w-[860px]">
        <svg
          viewBox={`0 0 ${CANVAS_W} ${CANVAS_H}`}
          class="block h-auto max-h-[268px] w-full select-none"
          role="img"
          aria-label="当前多显示器相对位置示意图"
        >
          {#each tiles as t (t.key)}
            {@const showName = t.w >= 74 && t.h >= 52}
            {@const showMeta = t.w >= 96 && t.h >= 70}
            {@const numFont = Math.max(18, Math.min(48, Math.round(Math.min(t.w * 0.34, t.h * 0.44))))}
            {@const fill = t.isPrimary
              ? t.isSelected
                ? '#7e22ce'
                : '#6b21a8'
              : t.isSelected
                ? '#1e3a5f'
                : '#232a36'}
            {@const stroke = t.isSelected
              ? t.isPrimary
                ? '#e9d5ff'
                : '#38bdf8'
              : t.isPrimary
                ? '#a855f7'
                : '#475569'}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <g
              role="button"
              tabindex="0"
              aria-label={`屏幕 ${t.badgeText} ${t.lead.friendlyName}`}
              class="cursor-pointer transition-opacity hover:opacity-95 focus:outline-none"
              onclick={() => onSelect(t.lead.monitorKey)}
              ondblclick={() => onIdentifyOne(t.lead)}
              onkeydown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  onSelect(t.lead.monitorKey);
                }
              }}
            >
              <rect
                x={t.x}
                y={t.y}
                width={t.w}
                height={t.h}
                rx="8"
                ry="8"
                {fill}
                {stroke}
                stroke-width={t.isSelected ? 2.6 : 1.4}
              />
              {#if t.isPrimary && t.w >= 68 && t.h >= 44}
                <rect
                  x={t.x + 7}
                  y={t.y + 6}
                  width="32"
                  height="16"
                  rx="8"
                  fill="rgba(255,255,255,0.22)"
                />
                <text
                  x={t.x + 23}
                  y={t.y + 17.5}
                  text-anchor="middle"
                  fill="#ffffff"
                  font-size="9.5"
                  font-weight="600"
                >主屏</text>
              {/if}
              {#if t.lead.rotation > 0 && t.w >= 72 && t.h >= 44}
                <text
                  x={t.x + t.w - 8}
                  y={t.y + 17}
                  text-anchor="end"
                  fill="rgba(226,232,240,0.85)"
                  font-size="9.5"
                >{t.lead.rotation}°</text>
              {/if}
              {#if t.members.length > 1 && t.w >= 72 && t.h >= 44}
                <text
                  x={t.x + t.w - 8}
                  y={t.y + 17}
                  text-anchor="end"
                  fill="#fde68a"
                  font-size="9.5"
                  font-weight="600"
                >复制</text>
              {/if}
              <text
                x={t.x + t.w / 2}
                y={t.y + t.h / 2 + (showName ? -4 : numFont * 0.34)}
                text-anchor="middle"
                fill="#ffffff"
                font-size={numFont}
                font-weight="700"
                font-family="Segoe UI, system-ui, sans-serif"
              >{t.badgeText}</text>
              {#if showName}
                <text
                  x={t.x + t.w / 2}
                  y={t.y + t.h / 2 + Math.min(20, t.h * 0.22)}
                  text-anchor="middle"
                  fill="rgba(241,245,249,0.92)"
                  font-size={t.w > 180 ? 12 : 10}
                  font-weight="500"
                >
                  {t.lead.friendlyName.length > 18
                    ? `${t.lead.friendlyName.slice(0, 17)}…`
                    : t.lead.friendlyName}
                </text>
              {/if}
              {#if showMeta}
                <text
                  x={t.x + t.w / 2}
                  y={t.y + t.h / 2 + Math.min(36, t.h * 0.36)}
                  text-anchor="middle"
                  fill="rgba(203,213,225,0.78)"
                  font-size="9.5"
                  font-family="Consolas, monospace"
                >
                  {isSimple
                    ? compactRes(t.lead)
                    : `${t.lead.deviceName.replace(/^\\\\\.\\/, '')} (${t.lead.posX},${t.lead.posY})`}
                </text>
              {/if}
            </g>
          {/each}
        </svg>
      </div>
    {/if}

    <!-- Bottom bar directly inside canvas card, echoing Windows Settings' "标识" button placement -->
    <div class="mt-2.5 flex flex-wrap items-center justify-between gap-2.5 border-t border-white/10 pt-2.5">
      {#if selectedMonitor}
        <div class="flex min-w-0 flex-wrap items-center gap-2 text-[12px]">
          <span
            class="inline-flex h-6 min-w-6 items-center justify-center rounded-md px-1.5 font-mono text-[12px] font-bold {selectedMonitor.attached
              ? selectedMonitor.isPrimary
                ? 'bg-purple-600 text-white'
                : 'bg-sky-500/25 text-sky-200 border border-sky-400/40'
              : 'bg-slate-700 text-slate-300'}"
          >
            {selectedMonitor.attached ? selectedMonitor.displayNumber : '关'}
          </span>
          <span class="truncate font-semibold text-slate-100">{selectedMonitor.friendlyName}</span>
          {#if selectedMonitor.outputTech}
            <span class="rounded bg-white/10 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
              {selectedMonitor.outputTech}
            </span>
          {/if}
          {#if selectedMonitor.attached}
            <span class="text-[11px] text-slate-400">
              {selectedMonitor.width}×{selectedMonitor.height}{#if selectedMonitor.refreshHz > 0} @ {selectedMonitor.refreshHz}Hz{/if}
              {#if !isSimple}
                · ({selectedMonitor.posX}, {selectedMonitor.posY})
              {/if}
            </span>
          {:else}
            <span class="text-[11px] text-amber-300">当前已关闭（未输出画面）</span>
          {/if}
        </div>
      {:else}
        <div></div>
      {/if}

      <div class="flex flex-wrap items-center gap-2">
        {#if selectedMonitor && selectedMonitor.attached}
          <button
            type="button"
            onclick={() => onIdentifyOne(selectedMonitor!)}
            disabled={busy}
            class="inline-flex items-center gap-1 rounded-lg border border-white/15 bg-white/5 px-2.5 py-1.5 text-[12px] font-medium text-slate-200 hover:border-sky-400/60 hover:bg-white/10 cursor-pointer"
            title="只在选中的这一块屏幕正中央弹出大号标识"
          >
            <Eye size={13} /><span>单独标识 #{selectedMonitor.displayNumber}</span>
          </button>
          {#if !selectedMonitor.isPrimary}
            <button
              type="button"
              onclick={() => onSetPrimary(selectedMonitor!)}
              disabled={busy}
              class="inline-flex items-center gap-1 rounded-lg border border-white/15 bg-white/5 px-2.5 py-1.5 text-[12px] font-medium text-slate-200 hover:border-purple-400/60 hover:bg-white/10 cursor-pointer"
            >
              <Star size={12.5} /><span>设为主屏</span>
            </button>
          {/if}
          <button
            type="button"
            onclick={() => onToggleMonitor(selectedMonitor!, false)}
            disabled={busy || activeMonitors.length <= 1}
            class="inline-flex items-center gap-1 rounded-lg border border-white/15 bg-white/5 px-2.5 py-1.5 text-[12px] font-medium text-slate-200 hover:border-rose-400/60 hover:text-rose-200 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
            title={activeMonitors.length <= 1
              ? '至少需要保留 1 块活跃显示器，防止全黑屏'
              : '临时断开此屏幕输出（稍后可一键重新开启并自动回到原位置）'}
          >
            <MonitorOff size={12.5} /><span>关闭此屏</span>
          </button>
        {:else if selectedMonitor && !selectedMonitor.attached}
          <button
            type="button"
            onclick={() => onToggleMonitor(selectedMonitor!, true)}
            disabled={busy}
            class="inline-flex items-center gap-1 rounded-lg bg-emerald-500/90 px-3 py-1.5 text-[12px] font-semibold text-slate-950 hover:bg-emerald-400 cursor-pointer"
          >
            <Power size={12.5} /><span>重新开启此屏</span>
          </button>
        {/if}

        <button
          type="button"
          onclick={onIdentifyAll}
          disabled={activeMonitors.length === 0}
          class="inline-flex items-center gap-1.5 rounded-lg bg-accent px-4 py-1.5 text-[12.5px] font-semibold text-accent-ink shadow-sm transition-all hover:brightness-110 active:scale-[0.98] disabled:opacity-45 cursor-pointer"
          title="像 Windows 显示设置一样，在每块实体屏幕上同时弹出大号数字标识（3 秒后自动关闭）"
        >
          {#if identifying}
            <Sparkles size={14} class="animate-pulse" /><span>标识显示中…</span>
          {:else}
            <ScanEye size={14} /><span>标识</span>
          {/if}
        </button>
      </div>
    </div>
  </div>

  <!-- Currently connected but turned-off monitors dock -->
  {#if disabledMonitors.length > 0}
    <div class="rounded-xl border border-dashed border-border-strong bg-surface/60 px-3.5 py-2.5 space-y-2">
      <div class="flex items-center gap-1.5 text-[11.5px] font-medium text-ink-muted">
        <MonitorOff size={13} class="text-warn" />
        <span>已连接但当前关闭的显示器（点击「开启」会自动按上次记住的位置点亮）：</span>
      </div>
      <div class="flex flex-wrap gap-2">
        {#each disabledMonitors as m (m.monitorKey)}
          <div
            class="flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-[12px] {selectedMonitor?.monitorKey === m.monitorKey
              ? 'border-accent bg-accent-soft/40'
              : 'border-border bg-panel-alt'}"
          >
            <button
              type="button"
              onclick={() => onSelect(m.monitorKey)}
              class="text-left cursor-pointer"
            >
              <span class="font-medium text-ink">{m.friendlyName}</span>
              {#if m.outputTech}
                <span class="ml-1 font-mono text-[10px] text-ink-subtle">{m.outputTech}</span>
              {/if}
              {#if m.preferredWidth > 0}
                <span class="ml-1 text-[10.5px] text-ink-subtle">
                  {m.preferredWidth}×{m.preferredHeight}
                </span>
              {/if}
            </button>
            <button
              type="button"
              onclick={() => onToggleMonitor(m, true)}
              disabled={busy}
              class="inline-flex items-center gap-1 rounded-md border border-emerald-500/40 bg-emerald-500/15 px-2 py-0.5 text-[11px] font-medium text-emerald-400 hover:bg-emerald-500/25 cursor-pointer"
            >
              <Power size={11} /><span>开启</span>
            </button>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</section>
