<script lang="ts">
  import { onDestroy } from 'svelte';
  import {
    Activity,
    Copy,
    Play,
    Route,
    Square,
    Trash2,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { NetAdapterInfo, PingProbeResult, TracerouteResult } from '../../lib/types';

  interface Props {
    isSimple: boolean;
    adapters?: NetAdapterInfo[];
  }

  let { isSimple, adapters = [] }: Props = $props();

  const MAX_POINTS = 100;
  const CHART_W = 880;
  const CHART_H = 165;
  const PAD_L = 44;
  const PAD_R = 14;
  const PAD_T = 12;
  const PAD_B = 20;

  let host = $state('223.5.5.5');
  let intervalMs = $state(1000);
  let timeoutMs = $state(1500);
  let running = $state(false);
  let inflight = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  let samples = $state<PingProbeResult[]>([]);

  // Traceroute state
  let traceBusy = $state(false);
  let traceMaxHops = $state(20);
  let traceProbes = $state(3);
  let traceRes = $state<TracerouteResult | null>(null);

  let defaultGateway = $derived.by(() => {
    for (const a of adapters) {
      if (a.status.toLowerCase() === 'up' && Array.isArray(a.gateway)) {
        const gw = a.gateway.find((g) => /^\d+\.\d+\.\d+\.\d+$/.test(g) && g !== '0.0.0.0');
        if (gw) return gw;
      }
    }
    return null;
  });

  let quickTargets = $derived.by(() => {
    const list: { label: string; host: string }[] = [];
    if (defaultGateway) {
      list.push({ label: `默认网关 (${defaultGateway})`, host: defaultGateway });
    }
    list.push(
      { label: '阿里 DNS · 223.5.5.5', host: '223.5.5.5' },
      { label: '腾讯 DNS · 119.29.29.29', host: '119.29.29.29' },
      { label: 'Cloudflare · 1.1.1.1', host: '1.1.1.1' },
      { label: 'Google · 8.8.8.8', host: '8.8.8.8' },
    );
    return list;
  });

  let stats = $derived.by(() => {
    const sent = samples.length;
    const okList = samples.filter((s) => s.ok && s.rttMs !== null);
    const rtts = okList.map((s) => s.rttMs as number);
    const lost = sent - okList.length;
    const lossPct = sent > 0 ? (lost / sent) * 100 : 0;
    const last = samples[samples.length - 1] ?? null;
    const min = rtts.length > 0 ? Math.min(...rtts) : null;
    const max = rtts.length > 0 ? Math.max(...rtts) : null;
    const avg = rtts.length > 0 ? rtts.reduce((a, b) => a + b, 0) / rtts.length : null;
    let jitter: number | null = null;
    if (rtts.length >= 2) {
      let sum = 0;
      for (let i = 1; i < rtts.length; i++) sum += Math.abs(rtts[i] - rtts[i - 1]);
      jitter = sum / (rtts.length - 1);
    } else if (rtts.length === 1) {
      jitter = 0;
    }
    return {
      sent,
      received: okList.length,
      lost,
      lossPct,
      last,
      min,
      max,
      avg,
      jitter,
      resolvedIp: last?.resolvedIp ?? okList[okList.length - 1]?.resolvedIp ?? null,
      ttl: last?.ttl ?? okList[okList.length - 1]?.ttl ?? null,
    };
  });

  let chart = $derived.by(() => {
    const innerW = CHART_W - PAD_L - PAD_R;
    const innerH = CHART_H - PAD_T - PAD_B;
    const okVals = samples.filter((s) => s.ok && s.rttMs !== null).map((s) => s.rttMs as number);
    const peak = okVals.length > 0 ? Math.max(...okVals) : 20;
    const yMax = Math.max(10, Math.ceil((peak * 1.22) / 5) * 5);
    const n = samples.length;
    const xOf = (idx: number) =>
      n <= 1 ? PAD_L + innerW : PAD_L + (innerW * idx) / (n - 1);
    const yOf = (ms: number) =>
      PAD_T + innerH * (1 - Math.max(0, Math.min(yMax, ms)) / yMax);

    // Split line into contiguous segments so packet loss creates clear gaps + red bars
    const segments: string[] = [];
    const areas: string[] = [];
    let curSeg: { x: number; y: number }[] = [];
    const baseY = PAD_T + innerH;
    const flush = () => {
      if (curSeg.length >= 2) {
        const line = curSeg
          .map((p, i) => `${i === 0 ? 'M' : 'L'} ${p.x.toFixed(1)} ${p.y.toFixed(1)}`)
          .join(' ');
        segments.push(line);
        areas.push(
          `${line} L ${curSeg[curSeg.length - 1].x.toFixed(1)} ${baseY.toFixed(1)} L ${curSeg[0].x.toFixed(1)} ${baseY.toFixed(1)} Z`,
        );
      }
      curSeg = [];
    };

    const lostXs: number[] = [];
    const okDots: { x: number; y: number; ms: number }[] = [];
    samples.forEach((s, i) => {
      const x = xOf(i);
      if (s.ok && s.rttMs !== null) {
        const y = yOf(s.rttMs);
        curSeg.push({ x, y });
        okDots.push({ x, y, ms: s.rttMs });
      } else {
        flush();
        lostXs.push(x);
      }
    });
    flush();

    return {
      yMax,
      yMid: Math.round(yMax / 2),
      yTop: yOf(yMax),
      yMidPx: yOf(yMax / 2),
      yBot: baseY,
      yAvg: stats.avg !== null ? yOf(stats.avg) : null,
      segments,
      areas,
      lostXs,
      lastDot: okDots[okDots.length - 1] ?? null,
      singleDot: okDots.length === 1 ? okDots[0] : null,
    };
  });

  let traceMaxAvg = $derived.by(() => {
    const hops = traceRes?.hops ?? [];
    const vals = hops.map((h) => h.maxMs ?? h.avgMs ?? 0);
    return Math.max(10, ...vals);
  });

  function fmtMs(v: number | null | undefined): string {
    if (v === null || v === undefined) return '—';
    return v < 1 ? `${v.toFixed(2)} ms` : `${v.toFixed(1)} ms`;
  }

  function latencyTone(ms: number | null | undefined): string {
    if (ms === null || ms === undefined) return 'text-ink-subtle';
    if (ms <= 45) return 'text-ok';
    if (ms <= 120) return 'text-warn';
    return 'text-danger';
  }

  async function doOnePing() {
    if (inflight || !appStore.inTauri) return;
    const target = host.trim();
    if (!target) {
      stopPing();
      return;
    }
    inflight = true;
    try {
      const res = await api.probeIcmpPing(target, timeoutMs);
      samples = [...samples.slice(-(MAX_POINTS - 1)), res];
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
      stopPing();
    } finally {
      inflight = false;
    }
  }

  function startPing() {
    if (!host.trim()) {
      appStore.pushToast('warn', '请输入目标 IPv4 地址或域名');
      return;
    }
    stopPing();
    running = true;
    void doOnePing();
    timer = setInterval(() => {
      void doOnePing();
    }, intervalMs);
  }

  function stopPing() {
    running = false;
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
  }

  function switchTarget(nextHost: string) {
    const wasRunning = running;
    stopPing();
    host = nextHost;
    samples = [];
    if (wasRunning) startPing();
  }

  function setIntervalPreset(ms: number) {
    intervalMs = ms;
    if (running) startPing();
  }

  async function startTrace() {
    if (!appStore.inTauri || traceBusy) return;
    if (!host.trim()) {
      appStore.pushToast('warn', '请先输入要追踪的目标 IPv4 或域名');
      return;
    }
    traceBusy = true;
    try {
      traceRes = await api.runIcmpTraceroute(host.trim(), traceMaxHops, 900, traceProbes);
      if (traceRes.cancelled) {
        appStore.pushToast('info', '已取消路由追踪');
      }
    } catch (err) {
      appStore.pushToast('error', `路由追踪失败：${formatApiError(err)}`);
    } finally {
      traceBusy = false;
    }
  }

  async function cancelTrace() {
    if (!appStore.inTauri) return;
    try {
      await api.cancelIcmpTraceroute();
    } catch {
      // ignore
    }
  }

  async function copySummary() {
    const lines: string[] = [
      `[WinDeck ICMP 诊断] 目标: ${host}${stats.resolvedIp ? ` (${stats.resolvedIp})` : ''}`,
      `已发 ${stats.sent} / 已收 ${stats.received} / 丢包 ${stats.lost} (${stats.lossPct.toFixed(1)}%)`,
      `延迟: 最小 ${fmtMs(stats.min)} · 平均 ${fmtMs(stats.avg)} · 最大 ${fmtMs(stats.max)} · 抖动 ${fmtMs(stats.jitter)}`,
    ];
    if (traceRes) {
      lines.push('', `Traceroute (${traceRes.hops.length} 跳, ${traceRes.elapsedMs}ms):`);
      for (const h of traceRes.hops) {
        lines.push(
          `  #${String(h.hop).padStart(2, '0')}  ${(h.ip ?? '* 请求超时').padEnd(16)}  丢包 ${h.lossPct.toFixed(0)}%  avg=${fmtMs(h.avgMs)}  jitter=${fmtMs(h.jitterMs)}`,
        );
      }
    }
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      appStore.pushToast('ok', '已复制 Ping / 路由诊断摘要');
    } catch {
      appStore.pushToast('error', '复制失败');
    }
  }

  onDestroy(() => {
    stopPing();
    if (traceBusy && appStore.inTauri) {
      void api.cancelIcmpTraceroute();
    }
  });
</script>

<div class="space-y-4">
  <!-- Continuous Ping Card -->
  <section class="rounded-xl border border-border bg-panel p-4 space-y-4">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-[260px] flex-1 space-y-0.5">
        <div class="flex items-center gap-2">
          <Activity size={16} class="text-accent" />
          <h3 class="text-[14.5px] font-semibold text-ink">
            {isSimple ? '连续 Ping 延迟与丢包监控' : '原生 ICMP 连续 Ping · 延迟抖动图'}
          </h3>
          {#if running}
            <span class="rounded-full border border-ok/35 bg-ok/12 px-2 py-0.5 text-[10.5px] font-medium text-ok">
              探测中 · {intervalMs} ms
            </span>
          {/if}
        </div>
        <p class="text-[12px] text-ink-subtle">
          直接调用 Windows <code class="font-mono text-[11px]">IcmpSendEcho</code>（零子进程），<strong>仅在点击开始后运行</strong>，离开页面自动停止。
        </p>
      </div>
      <div class="flex flex-wrap items-center gap-1.5">
        {#if samples.length > 0 || traceRes}
          <button
            type="button"
            onclick={() => void copySummary()}
            class="inline-flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[11.5px] text-ink-muted hover:text-ink cursor-pointer"
          >
            <Copy size={12.5} /><span>复制摘要</span>
          </button>
        {/if}
        {#if samples.length > 0}
          <button
            type="button"
            onclick={() => (samples = [])}
            class="inline-flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[11.5px] text-ink-muted hover:text-danger cursor-pointer"
          >
            <Trash2 size={12.5} /><span>清空曲线</span>
          </button>
        {/if}
      </div>
    </div>

    <!-- Target Input + Presets -->
    <div class="space-y-2">
      <div class="flex flex-wrap items-center gap-2">
        <input
          bind:value={host}
          onkeydown={(e) => {
            if (e.key === 'Enter') {
              if (running) stopPing();
              startPing();
            }
          }}
          placeholder="输入 IPv4 或域名（如 223.5.5.5、1.1.1.1、github.com）"
          class="min-w-56 flex-1 rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-[12.5px] text-ink outline-none focus:border-accent"
        />
        <div class="flex items-center gap-1 rounded-lg border border-border bg-surface p-0.5 text-[11px]">
          {#each [500, 1000, 2000] as ms (ms)}
            <button
              type="button"
              onclick={() => setIntervalPreset(ms)}
              class="rounded-md px-2 py-1 font-mono cursor-pointer {intervalMs === ms
                ? 'bg-accent text-accent-ink font-semibold'
                : 'text-ink-muted hover:text-ink'}"
            >
              {ms >= 1000 ? `${ms / 1000}s` : `${ms}ms`}
            </button>
          {/each}
        </div>
        {#if running}
          <button
            type="button"
            onclick={stopPing}
            class="inline-flex items-center gap-1.5 rounded-lg bg-danger px-3.5 py-1.5 text-[12.5px] font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            <Square size={12.5} /><span>停止 Ping</span>
          </button>
        {:else}
          <button
            type="button"
            onclick={startPing}
            disabled={!appStore.inTauri}
            class="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1.5 text-[12.5px] font-semibold text-accent-ink hover:opacity-90 disabled:opacity-50 cursor-pointer"
          >
            <Play size={13} /><span>开始 Ping</span>
          </button>
        {/if}
      </div>

      <div class="flex flex-wrap gap-1.5">
        {#each quickTargets as qt (qt.host)}
          <button
            type="button"
            onclick={() => switchTarget(qt.host)}
            class="rounded-md border px-2 py-0.5 text-[11px] cursor-pointer {host.trim() === qt.host
              ? 'border-accent bg-accent-soft text-accent font-medium'
              : 'border-border bg-surface text-ink-muted hover:text-ink'}"
          >
            {qt.label}
          </button>
        {/each}
      </div>
    </div>

    <!-- KPI strip -->
    <div class="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-5">
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[10.5px] text-ink-subtle">当前延迟</div>
        <div class="mt-1 font-mono text-[18px] font-semibold tabular-nums {stats.last && !stats.last.ok ? 'text-danger' : latencyTone(stats.last?.rttMs)}">
          {stats.last ? (stats.last.ok ? fmtMs(stats.last.rttMs) : '超时') : '—'}
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[10.5px] text-ink-subtle">平均延迟</div>
        <div class="mt-1 font-mono text-[18px] font-semibold tabular-nums {latencyTone(stats.avg)}">
          {fmtMs(stats.avg)}
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[10.5px] text-ink-subtle">抖动 (Jitter)</div>
        <div class="mt-1 font-mono text-[18px] font-semibold tabular-nums {stats.jitter !== null && stats.jitter > 15 ? 'text-warn' : 'text-ink'}">
          {fmtMs(stats.jitter)}
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[10.5px] text-ink-subtle">丢包率 ({stats.lost}/{stats.sent})</div>
        <div class="mt-1 font-mono text-[18px] font-semibold tabular-nums {stats.lossPct > 5 ? 'text-danger' : stats.lossPct > 0 ? 'text-warn' : 'text-ok'}">
          {stats.sent > 0 ? `${stats.lossPct.toFixed(1)}%` : '—'}
        </div>
      </div>
      <div class="rounded-xl border border-border bg-surface/55 p-3">
        <div class="text-[10.5px] text-ink-subtle">最小 / 最大 · TTL</div>
        <div class="mt-1 truncate font-mono text-[12.5px] font-semibold text-ink tabular-nums">
          {stats.min !== null ? `${stats.min.toFixed(1)} / ${stats.max?.toFixed(1)} ms` : '—'}
        </div>
        <div class="mt-0.5 truncate font-mono text-[10px] text-ink-subtle tabular-nums">
          {stats.resolvedIp ? `${stats.resolvedIp}${stats.ttl ? ` · TTL ${stats.ttl}` : ''}` : '等待开始'}
        </div>
      </div>
    </div>

    <!-- Real-time SVG Jitter Chart -->
    <div class="rounded-xl border border-border bg-surface/50 p-3 space-y-1.5">
      <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-ink-subtle">
        <span>最近 {samples.length}/{MAX_POINTS} 次 ICMP 采样曲线</span>
        <div class="flex items-center gap-3 text-[10.5px]">
          <span class="inline-flex items-center gap-1 text-accent">
            <span class="inline-block h-2 w-2 rounded-full bg-accent"></span>RTT (ms)
          </span>
          <span class="inline-flex items-center gap-1 text-ok">
            <span class="inline-block h-0.5 w-3 border-t border-dashed border-ok"></span>均值
          </span>
          <span class="inline-flex items-center gap-1 text-danger">
            <span class="inline-block h-2.5 w-1 rounded-xs bg-danger"></span>丢包 / 超时
          </span>
        </div>
      </div>

      <svg
        viewBox="0 0 {CHART_W} {CHART_H}"
        class="h-40 w-full select-none rounded-lg border border-border/60 bg-panel/60"
        role="img"
        aria-label="ICMP 连续延迟抖动曲线图"
      >
        <defs>
          <linearGradient id="wdPingAreaGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="var(--accent-main)" stop-opacity="0.28" />
            <stop offset="100%" stop-color="var(--accent-main)" stop-opacity="0.02" />
          </linearGradient>
        </defs>

        {#each [
          { y: chart.yTop, label: `${chart.yMax}ms` },
          { y: chart.yMidPx, label: `${chart.yMid}ms` },
          { y: chart.yBot, label: '0ms' },
        ] as g}
          <line
            x1={PAD_L}
            y1={g.y}
            x2={CHART_W - PAD_R}
            y2={g.y}
            stroke="var(--line-border-strong)"
            stroke-width="0.9"
            opacity="0.6"
          />
          <text
            x={PAD_L - 6}
            y={g.y + 3}
            text-anchor="end"
            class="fill-ink-subtle font-mono text-[8.5px]"
          >
            {g.label}
          </text>
        {/each}

        {#if chart.yAvg !== null}
          <line
            x1={PAD_L}
            y1={chart.yAvg}
            x2={CHART_W - PAD_R}
            y2={chart.yAvg}
            stroke="var(--status-ok)"
            stroke-dasharray="4 3"
            stroke-width="1.1"
            opacity="0.8"
          />
        {/if}

        {#each chart.lostXs as lx}
          <rect
            x={lx - 1.5}
            y={PAD_T}
            width="3"
            height={chart.yBot - PAD_T}
            fill="var(--status-danger)"
            opacity="0.55"
          />
        {/each}

        {#each chart.areas as ap}
          <path d={ap} fill="url(#wdPingAreaGrad)" />
        {/each}
        {#each chart.segments as sp}
          <path
            d={sp}
            fill="none"
            stroke="var(--accent-main)"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        {/each}

        {#if chart.lastDot}
          <circle
            cx={chart.lastDot.x}
            cy={chart.lastDot.y}
            r="3.2"
            fill="var(--accent-main)"
            stroke="var(--bg-solid)"
            stroke-width="1.4"
          />
        {/if}

        {#if samples.length === 0}
          <text
            x={CHART_W / 2}
            y={CHART_H / 2}
            text-anchor="middle"
            class="fill-ink-subtle text-[11px]"
          >
            点击「开始 Ping」绘制实时延迟与抖动曲线
          </text>
        {/if}
      </svg>
    </div>
  </section>

  <!-- Traceroute (Hop-by-Hop Jitter Table) -->
  <section class="rounded-xl border border-border bg-panel p-4 space-y-3">
    <div class="flex flex-wrap items-start justify-between gap-2">
      <div class="min-w-[260px] flex-1">
        <div class="flex items-center gap-2">
          <Route size={15.5} class="text-accent" />
          <h3 class="text-[14px] font-semibold text-ink">逐跳路由追踪与延迟定位 (Traceroute)</h3>
        </div>
        <p class="mt-0.5 text-[11.5px] text-ink-subtle">
          一眼定位是从路由器、运营商骨干网还是跨境出口开始跳 Ping 或丢包（部分节点禁 ICMP 超时回包会显示 <code class="font-mono">*</code>，后续能到达即正常）。
        </p>
      </div>
      <div class="flex flex-wrap items-center gap-2 shrink-0">
        {#if !isSimple}
          <label class="inline-flex items-center gap-1 text-[11px] text-ink-muted">
            <span>最多</span>
            <select
              bind:value={traceMaxHops}
              disabled={traceBusy}
              class="rounded-md border border-border bg-surface px-1.5 py-1 font-mono text-[11px] text-ink"
            >
              <option value={15}>15 跳</option>
              <option value={20}>20 跳</option>
              <option value={30}>30 跳</option>
            </select>
          </label>
          <label class="inline-flex items-center gap-1 text-[11px] text-ink-muted">
            <span>每跳</span>
            <select
              bind:value={traceProbes}
              disabled={traceBusy}
              class="rounded-md border border-border bg-surface px-1.5 py-1 font-mono text-[11px] text-ink"
            >
              <option value={2}>2 包</option>
              <option value={3}>3 包</option>
              <option value={4}>4 包</option>
            </select>
          </label>
        {/if}
        {#if traceBusy}
          <button
            type="button"
            onclick={() => void cancelTrace()}
            class="inline-flex items-center gap-1.5 rounded-lg border border-danger/40 bg-danger/12 px-3 py-1.5 text-[12px] font-medium text-danger hover:bg-danger/20 cursor-pointer"
          >
            <Square size={12} /><span>取消追踪</span>
          </button>
        {:else}
          <button
            type="button"
            onclick={() => void startTrace()}
            disabled={!appStore.inTauri}
            class="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent disabled:opacity-50 cursor-pointer"
          >
            <Route size={13} /><span>开始路由追踪</span>
          </button>
        {/if}
      </div>
    </div>

    {#if traceBusy}
      <div class="rounded-lg border border-border bg-surface/40 px-4 py-6 text-center text-[12px] text-ink-muted">
        正在对 <code class="font-mono text-ink">{host}</code> 执行原生 TTL 递增探测（最多 {traceMaxHops} 跳 × {traceProbes} 包）…
      </div>
    {:else if traceRes}
      <div class="flex flex-wrap items-center gap-3 text-[11px] text-ink-subtle">
        <span>目标 <code class="font-mono text-ink">{traceRes.host}</code> ({traceRes.resolvedIp})</span>
        <span>·</span>
        <span class={traceRes.reached ? 'text-ok font-medium' : 'text-warn'}>
          {traceRes.reached ? '已到达目标' : traceRes.cancelled ? '已手动取消' : '未收到终点回应'}
        </span>
        <span>·</span>
        <span class="font-mono tabular-nums">共 {traceRes.hops.length} 跳 · 耗时 {(traceRes.elapsedMs / 1000).toFixed(1)} s</span>
      </div>

      <div class="overflow-x-auto rounded-lg border border-border">
        <table class="w-full text-left text-[11.5px]">
          <thead class="border-b border-border bg-surface/70 text-[10.5px] text-ink-subtle">
            <tr>
              <th class="px-2.5 py-2 font-mono w-10">#</th>
              <th class="px-2.5 py-2">路由节点 IP</th>
              <th class="px-2.5 py-2 text-right">丢包</th>
              <th class="px-2.5 py-2 text-right">最小</th>
              <th class="px-2.5 py-2 text-right">平均</th>
              <th class="px-2.5 py-2 text-right">最大</th>
              <th class="px-2.5 py-2 text-right">抖动</th>
              <th class="px-2.5 py-2 w-40">延迟分布</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/60 font-mono tabular-nums">
            {#each traceRes.hops as h (h.hop)}
              <tr class="hover:bg-surface/40 {h.reachedTarget ? 'bg-ok/8' : ''}">
                <td class="px-2.5 py-1.5 text-ink-subtle">{h.hop}</td>
                <td class="px-2.5 py-1.5">
                  {#if h.ip}
                    <span class="text-ink">{h.ip}</span>
                    {#if h.reachedTarget}
                      <span class="ml-1.5 rounded bg-ok/15 px-1 py-0.5 font-sans text-[9.5px] text-ok">终点</span>
                    {:else if h.isPrivate}
                      <span class="ml-1.5 rounded bg-surface px-1 py-0.5 font-sans text-[9.5px] text-ink-subtle ring-1 ring-border">内网</span>
                    {/if}
                  {:else}
                    <span class="text-ink-subtle">* 请求超时</span>
                  {/if}
                </td>
                <td class="px-2.5 py-1.5 text-right {h.lossPct >= 100 ? 'text-ink-subtle' : h.lossPct > 0 ? 'text-danger' : 'text-ok'}">
                  {h.lossPct.toFixed(0)}%
                </td>
                <td class="px-2.5 py-1.5 text-right text-ink-muted">{fmtMs(h.minMs)}</td>
                <td class="px-2.5 py-1.5 text-right font-semibold {latencyTone(h.avgMs)}">{fmtMs(h.avgMs)}</td>
                <td class="px-2.5 py-1.5 text-right text-ink-muted">{fmtMs(h.maxMs)}</td>
                <td class="px-2.5 py-1.5 text-right text-ink-subtle">{fmtMs(h.jitterMs)}</td>
                <td class="px-2.5 py-1.5">
                  {#if h.avgMs !== null}
                    {@const minP = ((h.minMs ?? h.avgMs) / traceMaxAvg) * 100}
                    {@const maxP = ((h.maxMs ?? h.avgMs) / traceMaxAvg) * 100}
                    {@const avgP = (h.avgMs / traceMaxAvg) * 100}
                    <div class="relative h-2.5 w-full rounded-full bg-surface ring-1 ring-border/60">
                      <div
                        class="absolute top-0.5 bottom-0.5 rounded-full bg-accent/35"
                        style="left: {Math.min(96, minP)}%; width: {Math.max(4, maxP - minP)}%"
                      ></div>
                      <div
                        class="absolute top-0 bottom-0 w-1 rounded-full {h.avgMs > 120 ? 'bg-danger' : h.avgMs > 45 ? 'bg-warn' : 'bg-ok'}"
                        style="left: {Math.min(97, avgP)}%"
                      ></div>
                    </div>
                  {:else}
                    <span class="text-[10px] text-ink-subtle">—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <div class="rounded-lg border border-dashed border-border bg-surface/30 py-6 text-center text-[11.5px] text-ink-subtle">
        点击右上角「开始路由追踪」按 TTL 1 → {traceMaxHops} 逐跳绘制当前目标的网络路径与抖动。
      </div>
    {/if}
  </section>
</div>
