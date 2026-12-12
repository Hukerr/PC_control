<script lang="ts">
  import { ChevronRight, ExternalLink, Search, Sparkles, X } from 'lucide-svelte';
  import { PALETTE_ITEMS, type PaletteItem } from '../lib/catalog';
  import { appStore } from '../lib/stores/app.svelte';
  import ModuleIcon from './ModuleIcon.svelte';

  let query = $state('');
  let selectedIdx = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);

  let allItems = $derived.by(() => {
    const extItems: PaletteItem[] = appStore.externalTools.map((t) => ({
      id: `ext:${t.id}`,
      category: '我的外部工具',
      title: t.name,
      subtitle: t.description || t.exePath,
      keywords: [t.name, t.category, t.description, t.exePath, '外部', '绿色'],
      badge: t.runAsAdmin ? '管理员启动' : t.category,
      externalToolId: t.id,
    }));
    return [...PALETTE_ITEMS, ...extItems];
  });

  let filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return allItems;
    const tokens = q.split(/\s+/);
    return allItems.filter((item) => {
      const hay = `${item.title} ${item.subtitle} ${item.category} ${item.keywords.join(' ')}`.toLowerCase();
      return tokens.every((t) => hay.includes(t));
    });
  });

  $effect(() => {
    if (appStore.paletteOpen) {
      query = '';
      selectedIdx = 0;
      queueMicrotask(() => inputEl?.focus());
    }
  });

  $effect(() => {
    if (selectedIdx >= filtered.length) {
      selectedIdx = Math.max(0, filtered.length - 1);
    }
  });

  async function runItem(item: PaletteItem) {
    appStore.paletteOpen = false;
    if (item.externalToolId) {
      await appStore.launchExternalTool(item.externalToolId);
      return;
    }
    if (item.route) {
      appStore.navigate(item.route, item.tab ?? null, item.tab ? item.title : undefined);
      return;
    }
    if (item.nativeTool) {
      await appStore.openNativeTool(item.nativeTool, item.title);
      return;
    }
    switch (item.action) {
      case 'awake_off':
        await appStore.setKeepAwake('off');
        break;
      case 'awake_sys':
        await appStore.setKeepAwake('system_only');
        break;
      case 'awake_disp':
        await appStore.setKeepAwake('system_and_display');
        break;
      case 'unlock_uac':
        await appStore.unlockElevation();
        break;
      case 'lock_uac':
        await appStore.lockElevation();
        break;
      case 'ping_uac':
        await appStore.pingElevation();
        break;
      case 'unlock_cursor':
        await appStore.unlockCursorNow();
        break;
      case 'tray_only':
        await appStore.minimizeToTrayOnly();
        break;
      case 'theme_toggle':
        await appStore.cycleTheme();
        break;
      case 'ui_mode_toggle':
        await appStore.setUiMode(appStore.settings.uiMode === 'simple' ? 'expert' : 'simple');
        break;
      case 'lang_toggle':
        await appStore.setLanguage(appStore.settings.language === 'en-US' ? 'zh-CN' : 'en-US');
        break;
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      appStore.paletteOpen = false;
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (filtered.length > 0) selectedIdx = (selectedIdx + 1) % filtered.length;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (filtered.length > 0) selectedIdx = (selectedIdx - 1 + filtered.length) % filtered.length;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const target = filtered[selectedIdx];
      if (target) void runItem(target);
    }
  }
</script>

{#if appStore.paletteOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="fixed inset-0 z-50 flex items-start justify-center bg-black/40 px-4 pt-[12vh] backdrop-blur-[2px]"
    onclick={(e) => {
      if (e.target === e.currentTarget) appStore.paletteOpen = false;
    }}
    onkeydown={onKeydown}
  >
    <div
      class="dialog-in flex max-h-[68vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-border-strong shadow-2xl ring-1 ring-white/10 backdrop-blur-2xl"
      style="background-color: color-mix(in srgb, var(--bg-solid) 92%, transparent);"
      role="dialog"
      aria-modal="true"
      aria-label="全局命令搜索"
    >
      <div class="flex items-center gap-2.5 border-b border-border px-4 py-3">
        <Search size={16} class="shrink-0 text-ink-subtle" />
        <input
          bind:this={inputEl}
          bind:value={query}
          type="text"
          placeholder="输入关键词：Wi-Fi 密码、坏点、键盘、占用解锁、置顶、SMART、驱动、EcoQoS、NTP、WinGet…"
          class="flex-1 bg-transparent text-[13.5px] text-ink outline-none placeholder:text-ink-subtle"
        />
        <button
          type="button"
          onclick={() => (appStore.paletteOpen = false)}
          class="rounded p-1 text-ink-subtle hover:bg-surface hover:text-ink cursor-pointer"
          aria-label="关闭搜索"
        >
          <X size={15} />
        </button>
      </div>

      <div class="flex-1 overflow-y-auto p-2">
        {#if filtered.length === 0}
          <div class="py-10 text-center text-[13px] text-ink-subtle">
            未找到匹配「{query}」的模块、操作或系统工具
          </div>
        {:else}
          {#each filtered as item, idx (item.id)}
            {@const showHeader = idx === 0 || filtered[idx - 1].category !== item.category}
            {#if showHeader}
              <div class="px-2.5 pt-2.5 pb-1 text-[10.5px] font-semibold tracking-wider text-ink-subtle uppercase first:pt-1">
                {item.category}
              </div>
            {/if}
            {@const active = idx === selectedIdx}
            <button
              type="button"
              onmouseenter={() => (selectedIdx = idx)}
              onclick={() => void runItem(item)}
              class="flex w-full items-center gap-3 rounded-lg px-2.5 py-2 text-left transition-colors cursor-pointer {active
                ? 'bg-accent-soft text-ink'
                : 'text-ink-muted hover:bg-surface'}"
            >
              <div class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-border bg-panel">
                {#if item.route}
                  <ModuleIcon route={item.route} size={14} class={active ? 'text-accent' : 'text-ink-subtle'} />
                {:else if item.nativeTool}
                  <ExternalLink size={13.5} class={active ? 'text-accent' : 'text-ink-subtle'} />
                {:else}
                  <Sparkles size={13.5} class={active ? 'text-accent' : 'text-ink-subtle'} />
                {/if}
              </div>
              <div class="min-w-0 flex-1">
                <div class="truncate text-[13px] font-medium text-ink">{item.title}</div>
                <div class="truncate text-[11.5px] text-ink-subtle">{item.subtitle}</div>
              </div>
              {#if item.badge}
                <span class="shrink-0 rounded px-1.5 py-0.5 text-[10.5px] font-medium bg-surface text-ink-subtle ring-1 ring-border">
                  {item.badge}
                </span>
              {/if}
              <ChevronRight size={14} class="shrink-0 text-ink-subtle opacity-60" />
            </button>
          {/each}
        {/if}
      </div>

      <div class="flex items-center justify-between border-t border-border bg-panel-alt px-4 py-2 text-[11px] text-ink-subtle">
        <div class="flex items-center gap-3">
          <span><kbd class="font-mono">↑↓</kbd> 选择</span>
          <span><kbd class="font-mono">Enter</kbd> 执行/跳转</span>
          <span><kbd class="font-mono">Esc</kbd> 关闭</span>
        </div>
        <span>共 {filtered.length} 项</span>
      </div>
    </div>
  </div>
{/if}
