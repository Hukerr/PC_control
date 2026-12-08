<script lang="ts">
  import { Minimize2, Power } from 'lucide-svelte';
  import { MODULE_GROUPS, MODULES } from '../lib/catalog';
  import { formatBytes } from '../lib/format';
  import { prefetchView } from '../lib/routes';
  import { appStore } from '../lib/stores/app.svelte';
  import ModuleIcon from './ModuleIcon.svelte';

  let isBebop = $derived(appStore.settings.theme === 'bebop');
  const routeNumberMap = new Map(
    MODULES.map((m, i) => [m.id, String(i + 1).padStart(2, '0')]),
  );
</script>

<aside
  class="flex h-full shrink-0 flex-col border-r border-border bg-sidebar select-none {isBebop
    ? 'w-[208px]'
    : 'w-60'}"
>
  <!-- Brand -->
  <div class="flex items-center gap-2.5 px-3.5 {isBebop ? 'pt-3 pb-2.5 border-b border-border' : 'px-4 pt-4 pb-3.5'}">
    {#if isBebop}
      <div
        class="bebop-halftone flex h-8 w-8 shrink-0 items-center justify-center rounded-[4px] border border-[#0e0f12] text-[#0e0f12] shadow-[2px_2px_0_#d92b5a]"
        aria-hidden="true"
      >
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none">
          <circle cx="12" cy="12" r="9" stroke="#0e0f12" stroke-width="2.2" />
          <circle cx="12" cy="12" r="4.5" stroke="#0e0f12" stroke-width="1.4" stroke-dasharray="3 2" />
          <circle cx="12" cy="12" r="1.8" fill="#0e0f12" />
        </svg>
      </div>
    {:else}
      <div
        class="flex h-8.5 w-8.5 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-[#38bdf8] via-[#0284c7] to-[#004e9e] text-white shadow-sm ring-1 ring-white/20"
        style="box-shadow: 0 4px 14px -3px var(--accent-glow);"
        aria-hidden="true"
      >
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
          <rect x="4" y="6" width="16" height="2.2" rx="1.1" fill="white" fill-opacity="0.52" />
          <circle cx="9.5" cy="7.1" r="2.2" fill="white" />
          <rect x="4" y="10.9" width="16" height="2.2" rx="1.1" fill="white" fill-opacity="0.52" />
          <circle cx="15" cy="12" r="2.2" fill="white" />
          <rect x="4" y="15.8" width="16" height="2.2" rx="1.1" fill="white" fill-opacity="0.52" />
          <circle cx="11" cy="16.9" r="2.2" fill="white" />
        </svg>
      </div>
    {/if}
    <div class="min-w-0">
      <div class="flex items-center gap-1.5">
        <span class="truncate text-[14.5px] font-semibold tracking-tight text-ink {isBebop ? 'font-bold tracking-wider uppercase' : ''}">WinDeck</span>
        <span
          class="rounded px-1.5 py-0.5 font-mono text-[9.5px] font-semibold {isBebop
            ? 'rounded-[3px] bg-[#1a9e96]/22 text-[#2cc7bd] ring-1 ring-[#1a9e96]/45'
            : 'bg-accent-soft text-accent'}"
        >
          v{appStore.overview?.appVersion ?? '0.1.6'}
        </span>
      </div>
      <div class="truncate text-[10.5px] text-ink-subtle {isBebop ? 'font-mono tracking-wider text-[#9699a4]' : 'text-[11px]'}">
        {isBebop ? 'HI-FI SYSTEM DECK' : '轻量全功能本地控制中心'}
      </div>
    </div>
  </div>

  <!-- Navigation Groups (with hover/focus chunk prefetching for 0 ms click navigation) -->
  <nav class="flex-1 overflow-y-auto px-2.5 py-1 space-y-3.5" aria-label="主导航">
    {#each MODULE_GROUPS as group}
      <div>
        <div class="px-2.5 pb-1 text-[10px] font-semibold tracking-widest text-ink-subtle/85 uppercase">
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
              class="group relative flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.75 text-left text-[13px] cursor-pointer {active
                ? 'bg-panel font-semibold text-ink ring-1 ring-border-strong/70 shadow-xs'
                : 'text-ink-muted hover:bg-panel/65 hover:text-ink'}"
            >
              {#if active}
                <span
                  class="absolute left-0 top-1/2 -translate-y-1/2 bg-accent {isBebop
                    ? 'h-5 w-[3px] rounded-none'
                    : 'left-0.5 h-4.5 w-[3px] rounded-full'}"
                  style={isBebop ? '' : 'box-shadow: 0 0 8px var(--accent-glow);'}
                ></span>
              {/if}
              {#if isBebop}
                <span
                  class="w-4 shrink-0 font-mono text-[10px] font-bold tabular-nums {active
                    ? 'text-accent'
                    : 'text-ink-subtle/60 group-hover:text-ink-muted'}"
                >
                  {routeNumberMap.get(mod.id) ?? '00'}
                </span>
              {/if}
              <ModuleIcon
                route={mod.id}
                size={isBebop ? 14 : 15}
                class={active
                  ? 'text-accent shrink-0 transition-transform duration-150'
                  : 'text-ink-subtle group-hover:text-ink shrink-0 transition-transform duration-150 group-hover:translate-x-[1px]'}
              />
              <span class="flex-1 truncate {isBebop ? 'text-[12.5px]' : ''}">{mod.label}</span>
              {#if mod.id === 'settings' && appStore.lastUpdateCheck?.hasUpdate}
                <span
                  class="rounded-full px-1.5 py-0.5 text-[9.5px] font-semibold leading-none {isBebop
                    ? 'rounded-[3px] bg-[#d92b5a] text-[#f2efe9]'
                    : 'bg-accent text-accent-ink'}"
                >
                  新版
                </span>
              {:else if mod.id === 'network' && (appStore.ipTick?.snapshot.unreadChanges ?? 0) > 0}
                <span
                  class="rounded-full px-1.5 py-0.5 font-mono text-[9.5px] font-bold leading-none tabular-nums {isBebop
                    ? 'rounded-[3px] bg-[#d92b5a] text-[#f2efe9]'
                    : 'bg-danger text-white'}"
                  title="有未查看的 IP 变更记录"
                >
                  IP
                </span>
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

  <!-- Compact footer footprint & tray action (in bebop mode these move to the solid bottom deck bar) -->
  {#if !isBebop}
    <div class="border-t border-border bg-panel/35 px-3 py-2.5 space-y-2">
      <div
        class="flex items-center justify-between text-[11px] text-ink-subtle"
        title="当前 Rust 主进程工作集；关闭窗口转入纯托盘后会自动释放 WebView2 并回收工作集"
      >
        <span class="flex items-center gap-1.5">
          <span class="h-1.5 w-1.5 rounded-full bg-ok"></span>
          <span>Rust 宿主内存</span>
        </span>
        <span class="font-mono font-medium tabular-nums text-ink-muted">
          {appStore.overview ? formatBytes(appStore.overview.appWorkingSetBytes) : '—'}
        </span>
      </div>
      <div class="flex items-center gap-1.5">
        <button
          type="button"
          onclick={() => appStore.minimizeToTrayOnly()}
          disabled={!appStore.inTauri}
          title="销毁 WebView2 窗口并回收内存，仅留极轻纯 Rust 托盘常驻"
          class="flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-border bg-panel px-2 py-1.5 text-[11.5px] font-medium text-ink-muted hover:border-accent/50 hover:text-ink disabled:opacity-50 cursor-pointer"
        >
          <Minimize2 size={12.5} />
          <span>转入纯托盘</span>
        </button>
        <button
          type="button"
          onclick={() => appStore.quitApp()}
          disabled={!appStore.inTauri}
          title="完全退出 WinDeck（同时回收防休眠与提权 Worker）"
          class="flex items-center justify-center rounded-lg border border-border bg-panel p-1.5 text-ink-subtle hover:border-danger/50 hover:bg-danger/10 hover:text-danger disabled:opacity-50 cursor-pointer"
        >
          <Power size={13} />
        </button>
      </div>
    </div>
  {/if}
</aside>
