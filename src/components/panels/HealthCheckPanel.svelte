<script lang="ts">
  import {
    AlertTriangle,
    ArrowRight,
    CheckCircle2,
    Info,
    Loader2,
    Play,
    RefreshCw,
    ShieldAlert,
    Sparkles,
    Trash2,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { formatBytes } from '../../lib/format';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { HealthCheckReport } from '../../lib/types';

  let report = $state<HealthCheckReport | null>(null);
  let scanning = $state(false);
  let includeWinget = $state(false);
  let cleaningSafe = $state(false);

  let isSimple = $derived(appStore.settings.uiMode === 'simple');

  async function startScan() {
    if (!appStore.inTauri || scanning) return;
    scanning = true;
    try {
      report = await api.runHealthCheck(includeWinget);
      appStore.pushToast(
        'ok',
        `体检完成（耗时 ${(report.elapsedMs / 1000).toFixed(1)} 秒）：${report.dangerCount} 项需关注、${report.warnCount} 项可优化`,
      );
    } catch (err) {
      appStore.pushToast('error', `一键体检失败：${formatApiError(err)}`);
    } finally {
      scanning = false;
    }
  }

  async function cleanSafeCachesNow() {
    if (!report || report.safeCacheIds.length === 0 || cleaningSafe) return;
    cleaningSafe = true;
    appStore.busyLabel = `正在清理 ${report.safeCacheIds.length} 项免管理员安全缓存…`;
    try {
      const res = await api.executeAction('hardware.cache.clean', {
        ids: report.safeCacheIds,
      });
      appStore.pushToast('ok', res.message);
      await appStore.refreshAudits();
      await startScan();
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      cleaningSafe = false;
      appStore.busyLabel = null;
    }
  }

  function statusStyle(st: string): { card: string; badge: string } {
    switch (st) {
      case 'danger':
        return {
          card: 'border-danger/40 bg-danger/5',
          badge: 'bg-danger/15 text-danger',
        };
      case 'warn':
        return {
          card: 'border-warn/40 bg-warn/5',
          badge: 'bg-warn/15 text-warn',
        };
      case 'info':
        return {
          card: 'border-border bg-surface/60',
          badge: 'bg-accent-soft text-accent',
        };
      default:
        return {
          card: 'border-border bg-surface/40',
          badge: 'bg-ok/15 text-ok',
        };
    }
  }
</script>

<div class="space-y-4">
  <section class="rounded-xl border border-border bg-panel p-5">
    <div class="flex flex-wrap items-start justify-between gap-4">
      <div class="space-y-1">
        <div class="flex items-center gap-2">
          <Sparkles class="h-4.5 w-4.5 text-accent" />
          <h3 class="text-[15.5px] font-semibold text-ink">
            {isSimple ? '电脑一键体检（只查不乱删）' : '按需综合体检 · 并发只读聚合'}
          </h3>
        </div>
        <p class="max-w-2xl text-[12.5px] text-ink-subtle">
          {#if isSimple}
            一次帮你检查：失效自启动、可清理缓存、旧驱动残留、硬盘健康温度、C 盘空间、近 30 天蓝屏和系统还原点。不搞虚假焦虑打分，所有操作都由你决定。
          {:else}
            使用纯只读多线程并发扫描 6–7 个子系统（启动时绝不自动运行、不触发 UAC 弹窗、不修改任何文件或注册表）。
          {/if}
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2.5">
        <label class="flex cursor-pointer items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] text-ink-subtle select-none">
          <input
            type="checkbox"
            bind:checked={includeWinget}
            disabled={scanning}
            class="h-3.5 w-3.5 accent-accent"
          />
          <span>同时查 WinGet 软件更新（慢 ~10 秒）</span>
        </label>

        <button
          type="button"
          onclick={startScan}
          disabled={scanning || !appStore.inTauri}
          class="inline-flex items-center gap-2 rounded-lg bg-accent px-4 py-2 text-[13px] font-medium text-white shadow-sm transition hover:brightness-110 disabled:opacity-60"
        >
          {#if scanning}
            <Loader2 class="h-4 w-4 animate-spin" />
            <span>正在体检中…</span>
          {:else if report}
            <RefreshCw class="h-4 w-4" />
            <span>重新体检</span>
          {:else}
            <Play class="h-4 w-4" />
            <span>开始一键体检</span>
          {/if}
        </button>
      </div>
    </div>

    {#if report}
      <div class="mt-4 grid grid-cols-2 gap-3 sm:grid-cols-4">
        <div class="rounded-lg border border-border bg-surface px-3.5 py-2.5">
          <div class="text-[11px] text-ink-subtle">需重点关注</div>
          <div class="mt-0.5 font-mono text-[20px] font-semibold {report.dangerCount > 0 ? 'text-danger' : 'text-ok'}">
            {report.dangerCount}
          </div>
        </div>
        <div class="rounded-lg border border-border bg-surface px-3.5 py-2.5">
          <div class="text-[11px] text-ink-subtle">建议优化</div>
          <div class="mt-0.5 font-mono text-[20px] font-semibold {report.warnCount > 0 ? 'text-warn' : 'text-ink'}">
            {report.warnCount}
          </div>
        </div>
        <div class="rounded-lg border border-border bg-surface px-3.5 py-2.5">
          <div class="text-[11px] text-ink-subtle">状态正常</div>
          <div class="mt-0.5 font-mono text-[20px] font-semibold text-ok">
            {report.okCount}
          </div>
        </div>
        <div class="rounded-lg border border-border bg-surface px-3.5 py-2.5">
          <div class="text-[11px] text-ink-subtle">累计可回收参考</div>
          <div class="mt-0.5 font-mono text-[18px] font-semibold text-accent">
            {formatBytes(report.totalReclaimableBytes)}
          </div>
        </div>
      </div>

      <div class="mt-3 flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-ink-subtle">
        <span>扫描时间：{report.scannedAt} · 耗时 {(report.elapsedMs / 1000).toFixed(1)} 秒</span>
        {#if report.safeCacheIds.length > 0 && report.safeCacheBytes >= 1024 * 1024}
          <button
            type="button"
            onclick={cleanSafeCachesNow}
            disabled={cleaningSafe}
            class="inline-flex items-center gap-1.5 rounded-lg border border-accent/40 bg-accent-soft px-3 py-1.5 text-[12px] font-medium text-accent transition hover:brightness-95 disabled:opacity-60"
          >
            <Trash2 class="h-3.5 w-3.5" />
            <span>
              一键清理 {report.safeCacheIds.length} 项安全缓存（免弹窗 · 约 {formatBytes(report.safeCacheBytes)}）
            </span>
          </button>
        {/if}
      </div>
    {:else if !scanning}
      <div class="mt-4 rounded-lg border border-dashed border-border bg-surface/50 px-4 py-8 text-center">
        <p class="text-[13px] font-medium text-ink">点击右上角「开始一键体检」</p>
        <p class="mt-1 text-[12px] text-ink-subtle">
          为保持开机与日常零占用，本工具绝不在后台偷偷扫盘；常规体检通常 2–5 秒即可完成。
        </p>
      </div>
    {/if}
  </section>

  {#if report}
    <section class="space-y-2.5">
      {#each report.items as item (item.id)}
        {@const st = statusStyle(item.status)}
        <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3.5 {st.card}">
          <div class="flex min-w-0 flex-1 items-start gap-3">
            <div class="mt-0.5 shrink-0">
              {#if item.status === 'danger'}
                <ShieldAlert class="h-4.5 w-4.5 text-danger" />
              {:else if item.status === 'warn'}
                <AlertTriangle class="h-4.5 w-4.5 text-warn" />
              {:else if item.status === 'info'}
                <Info class="h-4.5 w-4.5 text-accent" />
              {:else}
                <CheckCircle2 class="h-4.5 w-4.5 text-ok" />
              {/if}
            </div>
            <div class="min-w-0 space-y-0.5">
              <div class="flex flex-wrap items-center gap-2">
                <span class="text-[11px] font-medium text-ink-subtle">{item.category}</span>
                <span class="text-[13.5px] font-semibold text-ink">{item.title}</span>
                <span class="rounded-full px-2 py-0.5 text-[11px] font-medium {st.badge}">
                  {item.statusLabel}
                </span>
              </div>
              <p class="text-[12.5px] text-ink">{item.summary}</p>
              {#if item.detail}
                <p class="text-[11.5px] text-ink-subtle">{item.detail}</p>
              {/if}
            </div>
          </div>

          {#if item.actionLabel && item.targetRoute}
            <button
              type="button"
              onclick={() =>
                appStore.navigate(item.targetRoute!, item.targetTab ?? undefined, item.title)
              }
              class="inline-flex shrink-0 items-center gap-1 rounded-lg border border-border bg-panel px-3 py-1.5 text-[12px] font-medium text-ink transition hover:border-accent/50 hover:text-accent"
            >
              <span>{item.actionLabel}</span>
              <ArrowRight class="h-3.5 w-3.5" />
            </button>
          {/if}
        </div>
      {/each}
    </section>
  {/if}
</div>
