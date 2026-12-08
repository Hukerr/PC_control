<script lang="ts">
  import { onMount } from 'svelte';
  import { Leaf, Plus, RefreshCw, Shield, Star, X } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { formatBytes } from '../../lib/format';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { EcoQosSnapshot } from '../../lib/types';

  let isSimple = $derived(appStore.settings.uiMode === 'simple');
  let eco = $state<EcoQosSnapshot | null>(null);
  let loading = $state(false);
  let busy = $state(false);
  let newWl = $state('');
  let procQuery = $state('');
  let showProcs = $state(false);

  let filteredProcs = $derived.by(() => {
    const list = eco?.processes ?? [];
    const q = procQuery.trim().toLowerCase();
    if (!q) return list;
    return list.filter((p) => p.name.toLowerCase().includes(q) || String(p.pid).includes(q));
  });

  onMount(() => {
    if (appStore.inTauri) void refresh();
  });

  async function refresh() {
    loading = true;
    try {
      eco = await api.getEcoqosSnapshot();
    } catch (err) {
      appStore.pushToast('error', `读取效率模式失败：${formatApiError(err)}`);
    } finally {
      loading = false;
    }
  }

  async function toggleAuto(next: boolean) {
    busy = true;
    try {
      const res = await api.executeAction('power.ecoqos.toggle_auto', { enabled: next });
      appStore.pushToast('ok', res.message);
      await Promise.all([refresh(), appStore.refreshAudits()]);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
    }
  }

  async function saveWhitelist(nextList: string[]) {
    busy = true;
    try {
      const res = await api.executeAction('power.ecoqos.whitelist.save', { whitelist: nextList });
      appStore.pushToast('ok', res.message);
      await refresh();
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
    }
  }

  async function addWhitelistItem() {
    const v = newWl.trim().toLowerCase();
    if (!v || !eco) return;
    const item = v.endsWith('.exe') ? v : `${v}.exe`;
    if (eco.whitelist.includes(item)) {
      newWl = '';
      return;
    }
    await saveWhitelist([...eco.whitelist, item]);
    newWl = '';
  }

  async function toggleSingleProcess(pid: number, name: string, enabled: boolean) {
    busy = true;
    try {
      const res = await api.executeAction('power.ecoqos.process.set', { pid, name, enabled });
      appStore.pushToast('info', res.message);
      await refresh();
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      busy = false;
    }
  }
</script>

<section class="rounded-xl border border-border bg-panel p-4 space-y-4">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="space-y-1">
      <div class="flex items-center gap-2">
        <Leaf size={16} class="text-ok" />
        <h3 class="text-[14.5px] font-semibold text-ink">
          {isSimple ? '后台自动省电降温（效率模式）' : '后台进程自动节流（Win11 EcoQoS）'}
        </h3>
        {#if eco?.autoEnabled}
          <span class="rounded-full bg-ok/15 px-2 py-0.5 text-[10.5px] font-medium text-ok">
            运行中 · 已节流 {eco.throttledCount} 个
          </span>
        {:else}
          <span class="rounded-full bg-surface px-2 py-0.5 text-[10.5px] text-ink-subtle ring-1 ring-border">
            已关闭（零后台唤醒）
          </span>
        {/if}
      </div>
      <p class="text-[12px] text-ink-subtle">
        自动把切到后台的程序降到 Windows 11 效率模式（优先跑能效核），你正在用的前台窗口保持满血流畅；关闭时立即全部恢复。
        <button
          type="button"
          onclick={() => appStore.navigate('hardware', 'cpu', 'CPU 防卡顿')}
          class="ml-1 font-medium text-accent hover:underline cursor-pointer"
        >
          只想在 CPU 满载时防卡顿留核？去用「智能 CPU 防卡顿」→
        </button>
      </p>
    </div>

    <div class="flex items-center gap-2">
      <button
        type="button"
        onclick={() =>
          void appStore.toggleFavorite({
            route: 'power',
            tab: 'ecoqos',
            label: '后台自动节流',
            desc: 'Win11 EcoQoS 自动节流后台进程省电降温',
          })}
        class="rounded-lg border border-border bg-surface p-1.5 text-ink-subtle hover:text-ink cursor-pointer"
        title="收藏到首页"
      >
        <Star
          size={13.5}
          class={appStore.isFavorite('power', 'ecoqos') ? 'text-warn' : ''}
          fill={appStore.isFavorite('power', 'ecoqos') ? 'currentColor' : 'none'}
        />
      </button>
      <button
        type="button"
        onclick={refresh}
        disabled={loading}
        class="rounded-lg border border-border bg-surface p-1.5 text-ink-muted hover:text-ink cursor-pointer"
        title="刷新状态"
      >
        <RefreshCw size={13.5} class={loading ? 'animate-spin' : ''} />
      </button>
      <button
        type="button"
        onclick={() => void toggleAuto(!(eco?.autoEnabled ?? false))}
        disabled={busy || !appStore.inTauri}
        class="rounded-lg px-3.5 py-1.5 text-[12.5px] font-medium transition-colors disabled:opacity-50 cursor-pointer {eco?.autoEnabled
          ? 'border border-border bg-surface text-ink hover:border-danger/50 hover:text-danger'
          : 'bg-ok text-white hover:opacity-90'}"
      >
        {eco?.autoEnabled ? '关闭自动节流' : '开启自动节流'}
      </button>
    </div>
  </div>

  {#if eco}
    <!-- Whitelist -->
    <div class="rounded-lg border border-border bg-surface/50 p-3 space-y-2.5">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div class="text-[12.5px] font-medium text-ink">
            免节流白名单（{eco.whitelist.length} 个）
          </div>
          <div class="text-[11px] text-ink-subtle">
            音乐播放器、录屏、远程控制、代理工具放在这里，切后台也不会掉帧或断音。
          </div>
        </div>
        <div class="flex items-center gap-1.5">
          <input
            bind:value={newWl}
            onkeydown={(e) => e.key === 'Enter' && void addWhitelistItem()}
            type="text"
            placeholder="添加进程名，如 steam.exe"
            class="w-44 rounded-md border border-border bg-panel px-2.5 py-1 text-[12px] font-mono text-ink outline-none focus:border-accent"
          />
          <button
            type="button"
            onclick={addWhitelistItem}
            disabled={busy || !newWl.trim()}
            class="flex items-center gap-1 rounded-md bg-accent px-2.5 py-1 text-[12px] text-white disabled:opacity-40 cursor-pointer"
          >
            <Plus size={12} /> 添加
          </button>
        </div>
      </div>
      <div class="flex flex-wrap gap-1.5">
        {#each eco.whitelist as item (item)}
          <span class="inline-flex items-center gap-1 rounded-full border border-border bg-panel px-2.5 py-0.5 font-mono text-[11px] text-ink-muted">
            {item}
            <button
              type="button"
              onclick={() => void saveWhitelist(eco!.whitelist.filter((x) => x !== item))}
              class="text-ink-subtle hover:text-danger cursor-pointer"
              aria-label={`移除 ${item}`}
            >
              <X size={11} />
            </button>
          </span>
        {/each}
      </div>
    </div>

    <!-- Optional Process List -->
    <div class="space-y-2">
      <div class="flex items-center justify-between">
        <button
          type="button"
          onclick={() => (showProcs = !showProcs)}
          class="text-[12px] font-medium text-accent hover:underline cursor-pointer"
        >
          {showProcs ? '收起进程级手动控制' : `展开手动控制单个进程（共 ${eco.processes.length} 个）`}
        </button>
        {#if showProcs}
          <input
            bind:value={procQuery}
            type="text"
            placeholder="搜索进程名…"
            class="w-44 rounded-md border border-border bg-surface px-2.5 py-1 text-[12px] text-ink outline-none focus:border-accent"
          />
        {/if}
      </div>

      {#if showProcs || !isSimple}
        <div class="max-h-72 overflow-y-auto divide-y divide-border rounded-lg border border-border">
          {#each filteredProcs as p (p.pid)}
            <div class="flex items-center justify-between gap-2 px-3 py-1.5 text-[12px]">
              <div class="flex min-w-0 items-center gap-2">
                <span class="truncate font-medium text-ink">{p.name}</span>
                {#if !isSimple}
                  <code class="font-mono text-[10.5px] text-ink-subtle">PID {p.pid}</code>
                {/if}
                {#if p.isForeground}
                  <span class="rounded bg-accent-soft px-1.5 py-0.5 text-[10px] text-accent">前台</span>
                {/if}
                {#if p.throttled}
                  <span class="rounded bg-ok/15 px-1.5 py-0.5 text-[10px] text-ok">效率模式</span>
                {/if}
                {#if p.whitelisted}
                  <span class="rounded bg-surface px-1.5 py-0.5 text-[10px] text-ink-subtle ring-1 ring-border">白名单</span>
                {/if}
              </div>
              <div class="flex shrink-0 items-center gap-2">
                <span class="font-mono text-[11px] text-ink-subtle">{formatBytes(p.workingSetBytes)}</span>
                {#if p.isProtected}
                  <Shield size={12} class="text-ink-subtle" />
                {:else}
                  <button
                    type="button"
                    onclick={() => void toggleSingleProcess(p.pid, p.name, !p.throttled)}
                    disabled={busy}
                    class="rounded border px-2 py-0.5 text-[11px] cursor-pointer {p.throttled
                      ? 'border-ok/40 bg-ok/10 text-ok'
                      : 'border-border bg-surface text-ink-muted hover:text-ink'}"
                  >
                    {p.throttled ? '恢复正常' : '节流'}
                  </button>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</section>
