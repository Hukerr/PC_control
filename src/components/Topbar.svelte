<script lang="ts">
  import {
    Coffee,
    Disc3,
    Lock,
    MemoryStick,
    Monitor,
    Moon,
    Pin,
    RefreshCw,
    Search,
    Shield,
    ShieldCheck,
    Star,
    Sun,
  } from 'lucide-svelte';
  import { api } from '../lib/api';
  import { getModuleMeta, MODULES } from '../lib/catalog';
  import { formatBytes, formatCountdown } from '../lib/format';
  import { appStore } from '../lib/stores/app.svelte';

  let refreshing = $state(false);
  let isBebop = $derived(appStore.settings.theme === 'bebop');
  let sessionCode = $derived(
    String(Math.max(1, MODULES.findIndex((m) => m.id === appStore.activeRoute) + 1)).padStart(
      2,
      '0',
    ),
  );
  let currentMod = $derived(getModuleMeta(appStore.activeRoute));
  let isFav = $derived(appStore.isFavorite(appStore.activeRoute, null));
  let awakeActive = $derived(
    appStore.overview ? appStore.overview.keepAwakeMode !== 'off' : false,
  );
  let liveMem = $derived(
    appStore.memTick?.monitorEnabled && appStore.memTick?.showTopbarPill
      ? appStore.memTick
      : null,
  );
  let liveMemTone = $derived.by(() => {
    if (!liveMem) return 'text-ink-muted border-border bg-surface';
    const pct = liveMem.current.loadPercent;
    const thr = liveMem.thresholdPercent;
    if (liveMem.autoReleaseEnabled && pct >= thr) {
      return 'text-danger border-danger/45 bg-danger/10';
    }
    if (pct >= Math.max(70, thr - 8)) {
      return 'text-warn border-warn/45 bg-warn/10';
    }
    return 'text-ink border-border bg-surface hover:border-accent/55';
  });

  async function forceRefreshGlobal() {
    if (!appStore.inTauri || refreshing) return;
    refreshing = true;
    try {
      api.clearCache();
      await Promise.all([appStore.refreshOverview(true), appStore.refreshElevation()]);
    } finally {
      setTimeout(() => {
        refreshing = false;
      }, 280);
    }
  }
</script>

<header
  class="flex shrink-0 items-center justify-between gap-3 border-b bg-panel px-5 {isBebop
    ? 'h-10 border-accent/25'
    : 'h-13.5 border-border shadow-[0_1px_0_0_var(--line-border)]'}"
>
  <!-- Current page title + star & desktop shortcut -->
  <div class="min-w-0 flex items-center gap-1.5">
    {#if isBebop}
      <span class="rounded-[3px] border border-accent/45 bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] font-bold text-accent tabular-nums">
        #{sessionCode}
      </span>
    {/if}
    <h1 class="truncate font-semibold tracking-tight text-ink {isBebop ? 'text-[13.5px]' : 'text-[14.5px]'}">{currentMod.label}</h1>
    {#if appStore.activeRoute !== 'overview'}
      <button
        type="button"
        onclick={() =>
          void appStore.toggleFavorite({
            route: currentMod.id,
            label: currentMod.label,
            desc: currentMod.shortDesc,
          })}
        title={isFav ? '取消收藏该页面' : '收藏到首页「我的常用」'}
        class="rounded-md p-1 hover:bg-surface cursor-pointer {isFav
          ? 'text-warn bebop-fav-active'
          : 'text-ink-subtle hover:text-ink'}"
      >
        <Star size={14} fill={isFav ? 'currentColor' : 'none'} />
      </button>
      <button
        type="button"
        onclick={() => void appStore.createDesktopShortcut(currentMod.id)}
        disabled={!appStore.inTauri}
        title="在桌面创建直达此页面的快捷方式（--open）"
        class="rounded-md p-1 text-ink-subtle hover:bg-surface hover:text-ink disabled:opacity-40 cursor-pointer"
      >
        <Pin size={13.5} />
      </button>
    {/if}
  </div>

  <!-- Global Search Trigger (Ctrl+K) -->
  <button
    type="button"
    onclick={() => (appStore.paletteOpen = true)}
    class="group flex w-76 max-w-[38vw] items-center justify-between gap-2 rounded-xl border border-border bg-surface/90 px-3 py-1.5 text-[12.5px] text-ink-subtle hover:border-accent/55 hover:bg-panel-alt hover:text-ink cursor-pointer"
  >
    <span class="flex items-center gap-2 truncate">
      <Search size={13.5} class="shrink-0 group-hover:text-accent" />
      <span class="truncate">搜索设置、标识屏幕、测速、自启动…</span>
    </span>
    <kbd class="shrink-0 rounded-md border border-border bg-panel px-1.5 py-0.5 font-mono text-[10px] text-ink-subtle">
      Ctrl K
    </kbd>
  </button>

  <!-- Right Status & Controls -->
  <div class="flex items-center gap-2 shrink-0">
    <!-- Global Simple / Expert Mode Segmented Switch -->
    <div
      class="flex items-center rounded-lg border border-border bg-surface p-0.5 text-[11.5px]"
      role="group"
      aria-label="界面复杂度模式"
      title="全局切换「简单模式 / 专业模式」"
    >
      <button
        type="button"
        onclick={() => void appStore.setUiMode('simple')}
        class="rounded-md px-2.5 py-0.5 font-medium cursor-pointer {appStore.settings.uiMode === 'simple'
          ? 'bg-panel text-ink shadow-xs ring-1 ring-border'
          : 'text-ink-subtle hover:text-ink'}"
      >
        简单
      </button>
      <button
        type="button"
        onclick={() => void appStore.setUiMode('expert')}
        class="rounded-md px-2.5 py-0.5 font-medium cursor-pointer {appStore.settings.uiMode === 'expert'
          ? 'bg-accent text-accent-ink shadow-xs'
          : 'text-ink-subtle hover:text-ink'}"
      >
        专业
      </button>
    </div>

    {#if liveMem}
      <button
        type="button"
        onclick={() => appStore.navigate('hardware', 'memory')}
        title={`实时内存：${formatBytes(liveMem.current.usedBytes)} / ${formatBytes(liveMem.current.totalBytes)} (${liveMem.current.loadPercent}%)${liveMem.autoReleaseEnabled ? ` · 自动释放阈值 ≥${liveMem.thresholdPercent}%` : ''} · 点击打开监控`}
        class="hidden items-center gap-1.5 rounded-lg border px-2 py-1 font-mono text-[11px] font-medium tabular-nums transition-colors cursor-pointer md:inline-flex {liveMemTone}"
      >
        <MemoryStick size={12.5} />
        <span>{liveMem.current.loadPercent}%</span>
      </button>
    {/if}

    {#if awakeActive}
      <button
        type="button"
        onclick={() => appStore.setKeepAwake('off')}
        title="点击关闭临时防休眠"
        class="flex items-center gap-1.5 rounded-lg border border-warn/35 bg-warn/12 px-2.5 py-1 text-[11.5px] font-medium text-warn hover:opacity-85 cursor-pointer"
      >
        <Coffee size={13} />
        <span>
          {appStore.overview?.keepAwakeMode === 'system_and_display' ? '屏幕常亮中' : '防休眠中'}
        </span>
      </button>
    {/if}

    <!-- On-demand UAC status pill -->
    {#if appStore.elevation.isSelfElevated}
      <div
        class="flex items-center gap-1.5 rounded-lg border border-ok/35 bg-ok/12 px-2.5 py-1 text-[11.5px] font-medium text-ok"
        title="主进程当前已以管理员身份运行"
      >
        <ShieldCheck size={13.5} />
        <span>管理员运行中</span>
      </div>
    {:else if appStore.elevation.active}
      <div class="flex items-center overflow-hidden rounded-lg border border-ok/35 bg-ok/12 text-[11.5px]">
        <span class="flex items-center gap-1.5 px-2.5 py-1 font-medium text-ok font-mono tabular-nums">
          <span class="h-1.5 w-1.5 rounded-full bg-ok animate-pulse"></span>
          <span>已授权 {formatCountdown(appStore.elevation.remainingSecs)}</span>
        </span>
        <button
          type="button"
          onclick={() => appStore.lockElevation()}
          title="立即锁定并销毁提权 Worker"
          class="flex items-center gap-1 border-l border-ok/25 px-2 py-1 text-ok hover:bg-ok/20 cursor-pointer"
        >
          <Lock size={12} />
          <span>锁定</span>
        </button>
      </div>
    {:else}
      <button
        type="button"
        onclick={() => appStore.unlockElevation()}
        disabled={!appStore.inTauri || !!appStore.busyLabel}
        title="点击提前开启按需管理员授权窗（将弹一次 UAC）"
        class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-2.5 py-1 text-[11.5px] font-medium text-ink-muted hover:border-border-strong hover:text-ink disabled:opacity-50 cursor-pointer"
      >
        <Shield size={13.5} />
        <span>标准权限</span>
      </button>
    {/if}

    <button
      type="button"
      onclick={() => void forceRefreshGlobal()}
      disabled={!appStore.inTauri || refreshing}
      title="清空快照缓存并立即刷新本机状态"
      class="flex h-7.5 w-7.5 items-center justify-center rounded-lg border border-border bg-panel-alt text-ink-muted hover:border-accent/50 hover:text-ink disabled:opacity-50 cursor-pointer"
    >
      <RefreshCw size={13.5} class={refreshing ? 'animate-spin text-accent' : ''} />
    </button>

    <button
      type="button"
      onclick={() => appStore.cycleTheme()}
      title="切换主题（跟随系统 / 浅色 / 深色 / 星际牛仔）"
      class="flex h-7.5 w-7.5 items-center justify-center rounded-lg border border-border bg-panel-alt hover:border-accent/50 hover:text-ink cursor-pointer {isBebop
        ? 'text-accent border-accent/45'
        : 'text-ink-muted'}"
    >
      {#if appStore.settings.theme === 'bebop'}
        <Disc3 size={13.5} />
      {:else if appStore.settings.theme === 'dark'}
        <Moon size={13.5} />
      {:else if appStore.settings.theme === 'light'}
        <Sun size={13.5} />
      {:else}
        <Monitor size={13.5} />
      {/if}
    </button>
  </div>
</header>
