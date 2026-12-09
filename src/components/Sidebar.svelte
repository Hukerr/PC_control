<script lang="ts">
  import { Minimize2, Power } from 'lucide-svelte';
  import { MODULE_GROUPS, MODULES } from '../lib/catalog';
  import { formatBytes } from '../lib/format';
  import { prefetchView } from '../lib/routes';
  import { appStore } from '../lib/stores/app.svelte';
  import type { RouteId } from '../lib/types';
  import ModuleIcon from './ModuleIcon.svelte';
  import WinDeckLogo from './WinDeckLogo.svelte';

  let isBebop = $derived(appStore.settings.theme === 'bebop');
  const routeNumberMap = new Map(
    MODULES.map((m, i) => [m.id, String(i + 1).padStart(2, '0')]),
  );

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

<aside
  class="flex h-full shrink-0 flex-col select-none overflow-hidden {isBebop
    ? 'w-[208px] border-r border-border bg-sidebar'
    : 'wd-sidebar-glass w-[224px] rounded-[15px]'}"
>
  <!-- Brand (draggable frameless region) -->
  <div
    data-tauri-drag-region
    class="flex shrink-0 items-center gap-2.5 px-3.5 {isBebop
      ? 'h-12 border-b border-border'
      : 'h-12'}"
  >
    {#if isBebop}
      <WinDeckLogo size={18} variant="badge" tone="bebop" />
      <div class="min-w-0 pointer-events-none">
        <div class="flex items-center gap-1.5">
          <span class="truncate text-[14px] font-bold tracking-wider uppercase text-ink">WinDeck</span>
          <span class="rounded-[3px] bg-[#1a9e96]/22 px-1.5 py-0.5 font-mono text-[9.5px] font-semibold text-[#2cc7bd] ring-1 ring-[#1a9e96]/45">
            v{appStore.overview?.appVersion ?? '0.1.14'}
          </span>
        </div>
        <div class="truncate font-mono text-[10px] tracking-wider text-[#9699a4]">
          HI-FI SYSTEM DECK
        </div>
      </div>
    {:else}
      <WinDeckLogo size={16} variant="badge" />
      <div class="flex min-w-0 items-baseline gap-1.5 pointer-events-none">
        <span class="truncate text-[13.5px] font-semibold tracking-tight text-ink">WinDeck</span>
        <span class="font-mono text-[11px] text-ink-subtle">
          v{appStore.overview?.appVersion ?? '0.1.14'}
        </span>
      </div>
    {/if}
  </div>

  <!-- Navigation Groups (hover/focus chunk prefetching preserved) -->
  <nav
    class="flex-1 overflow-y-auto px-2 pb-2 {isBebop ? 'py-1 space-y-3.5' : 'space-y-3'}"
    aria-label="主导航"
  >
    {#each MODULE_GROUPS as group}
      <div>
        <div
          class="px-2.5 pb-1 text-[11px] font-medium {isBebop
            ? 'text-[10px] font-semibold tracking-widest text-ink-subtle/85 uppercase'
            : 'text-ink-subtle/85 tracking-[0.015em]'}"
        >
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
              class="group relative flex w-full items-center gap-2.5 text-left cursor-pointer {isBebop
                ? `rounded-lg px-2.5 py-1.75 text-[12.5px] ${
                    active
                      ? 'bg-panel font-semibold text-ink ring-1 ring-border-strong/70 shadow-xs'
                      : 'text-ink-muted hover:bg-panel/65 hover:text-ink'
                  }`
                : `rounded-[9px] px-2 py-[5.5px] text-[12.5px] ${
                    active
                      ? 'wd-sidebar-item-active font-semibold text-ink'
                      : 'wd-sidebar-item font-normal text-ink-muted hover:text-ink'
                  }`}"
            >
              {#if isBebop && active}
                <span class="absolute left-0 top-1/2 h-5 w-[3px] -translate-y-1/2 bg-accent"></span>
              {/if}

              {#if isBebop}
                <span
                  class="w-4 shrink-0 font-mono text-[10px] font-bold tabular-nums {active
                    ? 'text-accent'
                    : 'text-ink-subtle/60 group-hover:text-ink-muted'}"
                >
                  {routeNumberMap.get(mod.id) ?? '00'}
                </span>
                <ModuleIcon
                  route={mod.id}
                  size={14}
                  class={active
                    ? 'text-accent shrink-0'
                    : 'text-ink-subtle group-hover:text-ink shrink-0'}
                />
              {:else}
                <span
                  class="wd-mac-badge flex h-[21px] w-[21px] shrink-0 items-center justify-center rounded-[6px] text-white"
                  style="background: {BADGE_GRADIENT[mod.id]};"
                  aria-hidden="true"
                >
                  <ModuleIcon route={mod.id} size={11.5} />
                </span>
              {/if}

              <span class="flex-1 truncate">{mod.label}</span>

              {#if mod.id === 'settings' && appStore.lastUpdateCheck?.hasUpdate}
                <span
                  class="px-1.5 py-0.5 text-[10px] font-semibold leading-none {isBebop
                    ? 'rounded-[3px] bg-[#d92b5a] text-[#f2efe9]'
                    : 'rounded-full bg-accent text-accent-ink'}"
                >
                  新版
                </span>
              {:else if mod.id === 'network' && (appStore.ipTick?.snapshot.unreadChanges ?? 0) > 0}
                {#if isBebop}
                  <span
                    class="rounded-[3px] bg-[#d92b5a] px-1.5 py-0.5 font-mono text-[9.5px] font-bold leading-none text-[#f2efe9] tabular-nums"
                    title="有未查看的 IP 变更记录"
                  >
                    IP
                  </span>
                {:else}
                  <span
                    class="h-1.5 w-1.5 shrink-0 rounded-full bg-accent"
                    title="有未查看的 IP 变更记录"
                  ></span>
                {/if}
              {:else if isBebop && active}
                <span class="flex h-2.5 shrink-0 items-end gap-[1.5px]" aria-hidden="true">
                  <span class="bebop-eq-bar bg-accent"></span>
                  <span class="bebop-eq-bar bebop-eq-bar-2 bg-[#1a9e96]"></span>
                  <span class="bebop-eq-bar bebop-eq-bar-3 bg-[#d92b5a]"></span>
                </span>
              {/if}
            </button>
          {/each}
        </div>
      </div>
    {/each}
  </nav>

  <!-- Quiet single-line footer (in bebop mode these live in BebopDeckBar) -->
  {#if !isBebop}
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
  {/if}
</aside>
