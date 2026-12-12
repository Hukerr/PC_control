<script lang="ts">
  import { Minimize2, Power } from 'lucide-svelte';
  import { MODULE_GROUPS, MODULES } from '../lib/catalog';
  import { formatBytes } from '../lib/format';
  import { prefetchView } from '../lib/routes';
  import { appStore } from '../lib/stores/app.svelte';
  import type { RouteId } from '../lib/types';
  import ModuleIcon from './ModuleIcon.svelte';
  import WinDeckLogo from './WinDeckLogo.svelte';

  /** Subtle Apple-style squircle icon badge gradients for Liquid Glass mode */
  const BADGE_GRADIENT: Record<RouteId, string> = {
    overview: 'linear-gradient(180deg, #3b9eff 0%, #0071e3 100%)',
    startup: 'linear-gradient(180deg, #5ac8fa 0%, #0a84ff 100%)',
    power: 'linear-gradient(180deg, #ffd426 0%, #f59e0b 100%)',
    schedule: 'linear-gradient(180deg, #ff9f40 0%, #ff6b2b 100%)',
    services: 'linear-gradient(180deg, #8e8e93 0%, #636366 100%)',
    network: 'linear-gradient(180deg, #4cd964 0%, #249b41 100%)',
    display: 'linear-gradient(180deg, #64d2ff 0%, #2563eb 100%)',
    software: 'linear-gradient(180deg, #a78bfa 0%, #6d5dfc 100%)',
    hardware: 'linear-gradient(180deg, #5e8aff 0%, #4361ee 100%)',
    toolbox: 'linear-gradient(180deg, #7c8594 0%, #4b5563 100%)',
    system: 'linear-gradient(180deg, #8b93a7 0%, #525b70 100%)',
    security: 'linear-gradient(180deg, #ff6b6b 0%, #e11d48 100%)',
    audit: 'linear-gradient(180deg, #38bdf8 0%, #0284c7 100%)',
    settings: 'linear-gradient(180deg, #9ca3af 0%, #6b7280 100%)',
  };
</script>

<aside class="wd-sidebar-glass flex h-full w-[224px] shrink-0 flex-col overflow-hidden rounded-[15px] select-none">
  <!-- Brand (draggable frameless region) -->
  <div data-tauri-drag-region class="flex h-12 shrink-0 items-center gap-2.5 px-3.5">
    <WinDeckLogo size={16} variant="badge" />
    <div class="flex min-w-0 items-baseline gap-1.5 pointer-events-none">
      <span class="truncate text-[13.5px] font-semibold tracking-tight text-ink">WinDeck</span>
      <span class="font-mono text-[11px] text-ink-subtle">
        v{appStore.overview?.appVersion ?? '0.1.18'}
      </span>
    </div>
  </div>

  <!-- Navigation Groups (hover/focus chunk prefetching preserved) -->
  <nav class="flex-1 space-y-3 overflow-y-auto px-2 pb-2" aria-label="主导航">
    {#each MODULE_GROUPS as group}
      <div>
        <div class="px-2.5 pb-1 text-[11px] font-medium tracking-[0.015em] text-ink-subtle/85">
          {group.label}
        </div>
        <div class="space-y-0.5">
          {#each MODULES.filter((m) => m.group === group.id) as mod}
            {@const active = appStore.activeRoute === mod.id}
            <button
              type="button"
              onmouseenter={() => prefetchView(mod.id)}
              onfocus={() => prefetchView(mod.id)}
              onclick={() => appStore.navigate(mod.id)}
              class="group relative flex w-full items-center gap-2.5 rounded-[9px] px-2 py-[5.5px] text-left text-[12.5px] cursor-pointer {active
                ? 'wd-sidebar-item-active font-semibold text-ink'
                : 'wd-sidebar-item font-normal text-ink-muted hover:text-ink'}"
            >
              <span
                class="wd-mac-badge flex h-[21px] w-[21px] shrink-0 items-center justify-center rounded-[6px] text-white"
                style="background: {BADGE_GRADIENT[mod.id]};"
                aria-hidden="true"
              >
                <ModuleIcon route={mod.id} size={11.5} />
              </span>

              <span class="flex-1 truncate">{mod.label}</span>

              {#if mod.id === 'settings' && appStore.updateStatus?.isStagedReady}
                <span
                  title="新版本已预下载并通过校验，点击进入设置即可秒重启更新"
                  class="rounded-full bg-ok px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white"
                >
                  就绪
                </span>
              {:else if mod.id === 'settings' && (appStore.updateStatus?.hasAvailableUpdate ?? appStore.lastUpdateCheck?.hasUpdate)}
                <span class="rounded-full bg-accent px-1.5 py-0.5 text-[10px] font-semibold leading-none text-accent-ink">
                  新版
                </span>
              {:else if mod.id === 'network' && (appStore.ipTick?.snapshot.unreadChanges ?? 0) > 0}
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full bg-accent"
                  title="有未查看的 IP 变更记录"
                ></span>
              {/if}
            </button>
          {/each}
        </div>
      </div>
    {/each}
  </nav>

  <!-- Quiet single-line footer -->
  <div class="flex h-10 shrink-0 items-center justify-between gap-2 border-t border-border px-3 text-[11.5px] text-ink-muted">
    <span
      class="inline-flex min-w-0 items-center gap-1.5 font-mono tabular-nums"
      title="当前 Rust 主进程工作集；转入纯托盘后会自动释放 WebView2 并回收至 ~0.95 MB"
    >
      <span class="h-1.5 w-1.5 shrink-0 rounded-full bg-ok"></span>
      <span class="truncate">
        {appStore.overview ? formatBytes(appStore.overview.appWorkingSetBytes) : '—'}
      </span>
    </span>
    <div class="flex shrink-0 items-center gap-0.5">
      <button
        type="button"
        onclick={() => appStore.minimizeToTrayOnly()}
        disabled={!appStore.inTauri}
        title="销毁 WebView2 窗口并回收内存，仅留极轻纯 Rust 托盘常驻"
        class="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11.5px] text-ink-muted hover:bg-panel-alt hover:text-ink disabled:opacity-40 cursor-pointer"
      >
        <Minimize2 size={12} />
        <span>托盘</span>
      </button>
      <button
        type="button"
        onclick={() => appStore.quitApp()}
        disabled={!appStore.inTauri}
        title="完全退出 WinDeck（同时回收防休眠与提权 Worker）"
        class="inline-flex items-center justify-center rounded-md p-1 text-ink-subtle hover:bg-danger/15 hover:text-danger disabled:opacity-40 cursor-pointer"
      >
        <Power size={12.5} />
      </button>
    </div>
  </div>
</aside>
