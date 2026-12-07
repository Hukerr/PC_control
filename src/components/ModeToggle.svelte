<script lang="ts">
  import { appStore } from '../lib/stores/app.svelte';

  let isSimple = $derived(appStore.settings.uiMode === 'simple');
</script>

<div
  class="flex items-center rounded-lg border border-border-strong/80 bg-surface p-0.5 text-[12px]"
  role="group"
  aria-label="切换简单或专业模式"
>
  <button
    type="button"
    onclick={() => void appStore.setUiMode('simple')}
    class="rounded-md px-3 py-1 font-medium cursor-pointer {isSimple
      ? 'bg-accent text-accent-ink shadow-xs'
      : 'text-ink-muted hover:text-ink'}"
  >
    简单模式
  </button>
  <button
    type="button"
    onclick={() => void appStore.setUiMode('expert')}
    class="rounded-md px-3 py-1 font-medium cursor-pointer {!isSimple
      ? 'bg-accent text-accent-ink shadow-xs'
      : 'text-ink-muted hover:text-ink'}"
  >
    专业模式
  </button>
</div>
