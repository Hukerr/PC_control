<script lang="ts">
  import { AlertTriangle, CheckCircle2, Info, X, XCircle } from 'lucide-svelte';
  import { appStore } from '../lib/stores/app.svelte';
</script>

{#if appStore.toasts.length > 0}
  <div class="pointer-events-none fixed right-5 bottom-5 z-50 flex max-w-sm flex-col gap-2">
    {#each appStore.toasts as t (t.id)}
      <div
        role="status"
        class="toast-in pointer-events-auto relative flex items-start gap-2.5 overflow-hidden rounded-xl border py-2.5 pr-3 pl-4 text-[12.5px] text-ink shadow-xl ring-1 ring-black/15 backdrop-blur-2xl {t.kind === 'ok'
          ? 'border-ok/40'
          : t.kind === 'warn'
            ? 'border-warn/45'
            : t.kind === 'error'
              ? 'border-danger/45'
              : 'border-border-strong'}"
        style="background-color: color-mix(in srgb, var(--bg-solid) 92%, transparent);"
      >
        <span
          class="absolute top-0 bottom-0 left-0 w-1 {t.kind === 'ok'
            ? 'bg-ok'
            : t.kind === 'warn'
              ? 'bg-warn'
              : t.kind === 'error'
                ? 'bg-danger'
                : 'bg-accent'}"
        ></span>
        {#if t.kind === 'ok'}
          <CheckCircle2 size={15} class="mt-0.5 shrink-0 text-ok" />
        {:else if t.kind === 'warn'}
          <AlertTriangle size={15} class="mt-0.5 shrink-0 text-warn" />
        {:else if t.kind === 'error'}
          <XCircle size={15} class="mt-0.5 shrink-0 text-danger" />
        {:else}
          <Info size={15} class="mt-0.5 shrink-0 text-accent" />
        {/if}
        <span class="min-w-0 flex-1 leading-snug">{t.message}</span>
        <button
          type="button"
          onclick={() => appStore.dismissToast(t.id)}
          aria-label="关闭通知"
          class="-mr-1 shrink-0 rounded p-0.5 text-ink-subtle hover:bg-surface hover:text-ink cursor-pointer"
        >
          <X size={13} />
        </button>
      </div>
    {/each}
  </div>
{/if}
