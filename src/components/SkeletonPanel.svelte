<script lang="ts">
  interface Props {
    label?: string;
    cards?: number;
  }
  let { label = '正在加载页面…', cards = 4 }: Props = $props();
</script>

<div class="mx-auto max-w-5xl space-y-4 view-enter" aria-busy="true" aria-label={label}>
  <div class="rounded-xl border border-border bg-panel px-5 py-4 space-y-2.5">
    <div class="skeleton-bar h-5 w-52 rounded-md"></div>
    <div class="skeleton-bar h-3.5 w-96 max-w-full rounded-md opacity-70"></div>
  </div>
  <div class="grid grid-cols-1 gap-3.5 md:grid-cols-2">
    {#each Array.from({ length: cards }, (_, i) => i) as idx (idx)}
      <div class="rounded-xl border border-border bg-panel p-5 space-y-3">
        <div class="flex items-center justify-between gap-3">
          <div class="skeleton-bar h-4 w-36 rounded-md"></div>
          <div class="skeleton-bar h-6 w-16 rounded-full opacity-75"></div>
        </div>
        <div class="skeleton-bar h-3 w-full rounded-md opacity-65"></div>
        <div class="skeleton-bar h-3 w-3/4 rounded-md opacity-50"></div>
        <div class="skeleton-bar h-8 w-full rounded-lg opacity-45"></div>
      </div>
    {/each}
  </div>
</div>
