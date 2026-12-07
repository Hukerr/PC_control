<script lang="ts">
  import { onMount } from 'svelte';
  import { CheckCircle2, Clock, Gauge, RefreshCw, Star, Wrench } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { NtpProbeResult, TimeSyncSnapshot } from '../../lib/types';

  let isSimple = $derived(appStore.settings.uiMode === 'simple');
  let snap = $state<TimeSyncSnapshot | null>(null);
  let probes = $state<NtpProbeResult[]>([]);
  let loading = $state(false);
  let probing = $state(false);
  let busy = $state(false);
  let customHost = $state('');

  onMount(() => {
    if (appStore.inTauri) void refresh();
  });

  async function refresh() {
    loading = true;
    try {
      snap = await api.getTimesyncSnapshot();
    } catch (err) {
      appStore.pushToast('error', `读取时间同步状态失败：${formatApiError(err)}`);
    } finally {
      loading = false;
    }
  }

  async function runProbe() {
    probing = true;
    try {
      probes = await api.probeNtpServers(customHost.trim() || undefined);
      const best = probes.find((p) => p.reachable);
      if (best) {
        appStore.pushToast('info', `测速完成，最快节点：${best.label} (${best.rttMs} ms)`);
      }
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      probing = false;
    }
  }

  async function setServer(host: string) {
    busy = true;
    appStore.busyLabel = `正在切换 NTP 时间源为 ${host} 并校时…`;
    try {
      const res = await api.executeAction('schedule.ntp.set_server', { server: host });
      appStore.pushToast('ok', res.message);
      await Promise.all([refresh(), appStore.refreshElevation(), appStore.refreshAudits()]);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
      appStore.busyLabel = null;
    }
  }

  async function syncNow() {
    busy = true;
    appStore.busyLabel = '正在强制同步系统时间…';
    try {
      const res = await api.executeAction('schedule.ntp.sync_now', {});
      appStore.pushToast('ok', res.message);
      await Promise.all([refresh(), appStore.refreshElevation(), appStore.refreshAudits()]);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
      appStore.busyLabel = null;
    }
  }

  async function repairService() {
    busy = true;
    appStore.busyLabel = '正在重新注册并修复 w32time 服务…';
    try {
      const res = await api.executeAction('schedule.ntp.repair', {
        server: snap?.currentServer || 'ntp.aliyun.com',
      });
      appStore.pushToast('ok', res.message);
      await Promise.all([refresh(), appStore.refreshElevation(), appStore.refreshAudits()]);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
      appStore.busyLabel = null;
    }
  }

  function probeFor(host: string): NtpProbeResult | undefined {
    return probes.find((p) => p.host.toLowerCase() === host.toLowerCase());
  }

  function fmtOffset(ms: number | null): string {
    if (ms === null) return '';
    const abs = Math.abs(ms);
    if (abs < 50) return '精准（偏差 <50ms）';
    const sec = (abs / 1000).toFixed(2);
    return ms > 0 ? `本机慢 ${sec}s` : `本机快 ${sec}s`;
  }
</script>

<section class="rounded-xl border border-border bg-panel p-4 space-y-4">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="space-y-0.5">
      <div class="flex items-center gap-2">
        <Clock size={16} class="text-accent" />
        <h3 class="text-[14.5px] font-semibold text-ink">
          {isSimple ? '电脑时间校准与对时服务器' : 'NTP 时间同步与 w32time 服务修复'}
        </h3>
        {#if snap}
          <span
            class="rounded-full px-2 py-0.5 text-[10.5px] font-medium {snap.serviceRunning
              ? 'bg-ok/15 text-ok'
              : 'bg-warn/15 text-warn'}"
          >
            {snap.serviceRunning ? '时间服务运行中' : '时间服务未启动'}
          </span>
        {/if}
      </div>
      <p class="text-[12px] text-ink-subtle">
        解决 Windows 默认时间源超时、系统时间变慢或网站 HTTPS 证书报错。支持一键测速、切换国内节点并校时（可回滚）。
      </p>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() =>
          void appStore.toggleFavorite({
            route: 'schedule',
            tab: 'ntp',
            label: 'NTP 时间同步',
            desc: '测速切换国内 NTP 服务器并一键校时',
          })}
        class="rounded-lg border border-border bg-surface p-1.5 text-ink-subtle hover:text-ink cursor-pointer"
        title="收藏到首页"
      >
        <Star
          size={13.5}
          class={appStore.isFavorite('schedule', 'ntp') ? 'text-warn' : ''}
          fill={appStore.isFavorite('schedule', 'ntp') ? 'currentColor' : 'none'}
        />
      </button>
      <button
        type="button"
        onclick={runProbe}
        disabled={probing || !appStore.inTauri}
        class="flex items-center gap-1 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] text-ink hover:border-accent cursor-pointer"
      >
        <Gauge size={13} />
        <span>{probing ? '测速中…' : '测延迟与偏差'}</span>
      </button>
      <button
        type="button"
        onclick={syncNow}
        disabled={busy || !appStore.inTauri}
        class="flex items-center gap-1 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-white hover:opacity-90 disabled:opacity-50 cursor-pointer"
      >
        <RefreshCw size={13} class={busy ? 'animate-spin' : ''} />
        <span>立即校时</span>
      </button>
      <button
        type="button"
        onclick={repairService}
        disabled={busy || !appStore.inTauri}
        class="flex items-center gap-1 rounded-lg border border-warn/40 bg-warn/10 px-2.5 py-1.5 text-[12px] text-warn hover:bg-warn hover:text-white disabled:opacity-50 cursor-pointer"
      >
        <Wrench size={12.5} />
        <span>修复服务</span>
      </button>
    </div>
  </div>

  {#if snap}
    <div class="grid gap-3 sm:grid-cols-3 text-[12.5px]">
      <div class="rounded-lg border border-border bg-surface/60 p-3">
        <div class="text-[11px] text-ink-subtle">当前时间服务器</div>
        <div class="mt-0.5 truncate font-mono font-semibold text-ink">{snap.currentServer}</div>
      </div>
      <div class="rounded-lg border border-border bg-surface/60 p-3">
        <div class="text-[11px] text-ink-subtle">本机读取时间</div>
        <div class="mt-0.5 font-mono font-semibold text-ink">{snap.localTimeIso}</div>
      </div>
      <div class="rounded-lg border border-border bg-surface/60 p-3">
        <div class="text-[11px] text-ink-subtle">状态摘要（启动类型：{snap.serviceStartType}）</div>
        <div class="mt-0.5 truncate text-ink-muted" title={snap.statusSummary}>{snap.statusSummary}</div>
      </div>
    </div>

    <div class="grid gap-2.5 md:grid-cols-2">
      {#each snap.presets as p (p.host)}
        {@const active = snap.currentServer.toLowerCase() === p.host.toLowerCase()}
        {@const pr = probeFor(p.host)}
        <div class="flex items-center justify-between gap-3 rounded-lg border p-3 {active
          ? 'border-accent bg-accent-soft/40'
          : 'border-border bg-surface/40'}">
          <div class="min-w-0 space-y-0.5">
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="text-[13px] font-medium text-ink">{p.label}</span>
              {#if active}
                <span class="inline-flex items-center gap-0.5 rounded-full bg-accent px-2 py-0.5 text-[10px] text-white">
                  <CheckCircle2 size={10} /> 使用中
                </span>
              {/if}
              {#if pr}
                {#if pr.reachable}
                  <span class="rounded bg-ok/15 px-1.5 py-0.5 font-mono text-[10.5px] text-ok">
                    {pr.rttMs} ms
                  </span>
                  <span class="text-[10.5px] text-ink-subtle">{fmtOffset(pr.offsetMs)}</span>
                {:else}
                  <span class="rounded bg-danger/15 px-1.5 py-0.5 text-[10.5px] text-danger">
                    {pr.error || '超时'}
                  </span>
                {/if}
              {/if}
            </div>
            <p class="text-[11.5px] text-ink-subtle">{p.desc}</p>
            {#if !isSimple}
              <code class="font-mono text-[10.5px] text-ink-subtle">{p.host}</code>
            {/if}
          </div>
          <button
            type="button"
            onclick={() => void setServer(p.host)}
            disabled={busy || active}
            class="shrink-0 rounded-md border px-2.5 py-1 text-[12px] cursor-pointer disabled:opacity-40 {active
              ? 'border-accent/30 bg-panel text-accent'
              : 'border-border bg-panel text-ink hover:border-accent hover:text-accent'}"
          >
            {active ? '当前' : '切换'}
          </button>
        </div>
      {/each}
    </div>

    {#if !isSimple}
      <div class="flex gap-2">
        <input
          bind:value={customHost}
          type="text"
          placeholder="自定义 NTP 域名，例如 pool.ntp.org"
          class="flex-1 rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-[12px] text-ink outline-none focus:border-accent"
        />
        <button
          type="button"
          onclick={() => customHost.trim() && void setServer(customHost.trim())}
          disabled={busy || !customHost.trim()}
          class="rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] text-ink hover:border-accent disabled:opacity-40 cursor-pointer"
        >
          应用自定义源
        </button>
      </div>
      <details class="rounded-lg border border-border bg-surface/50 px-3 py-2 text-[11.5px]">
        <summary class="cursor-pointer text-ink-muted">查看 w32tm /query /status 原始输出</summary>
        <pre class="mt-2 overflow-x-auto whitespace-pre-wrap font-mono text-[11px] text-ink-subtle">{snap.rawStatus}</pre>
      </details>
    {/if}
  {:else if loading}
    <div class="py-6 text-center text-[12.5px] text-ink-subtle">正在读取时间同步状态…</div>
  {/if}
</section>
