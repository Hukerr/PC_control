<script lang="ts">
  interface Props {
    /** Rendered mark SVG size in px */
    size?: number;
    /** Optional badge container mode */
    variant?: 'badge' | 'bare';
    /** Theme-aware tone (defaults to Liquid Glass auto contrast) */
    tone?: 'auto' | 'light' | 'dark' | 'bebop';
    class?: string;
  }

  let { size = 18, variant = 'bare', tone = 'auto', class: className = '' }: Props = $props();
  const maskId = `wd-logo-mask-${Math.random().toString(36).slice(2, 9)}`;
</script>

{#if variant === 'badge'}
  <span
    class="wd-logo-badge inline-flex shrink-0 items-center justify-center select-none {tone === 'bebop'
      ? 'rounded-[4px] border border-[#0e0f12] bg-[#f2c12e] text-[#0e0f12] shadow-[2px_2px_0_#d92b5a]'
      : 'rounded-[8px]'} {className}"
    style="width: {size + 10}px; height: {size + 10}px;"
    aria-hidden="true"
  >
    <svg width={size} height={size} viewBox="0 0 32 32" fill="none">
      <defs>
        <mask id={maskId}>
          <rect width="32" height="32" fill="white" />
          <!-- Cutout pill track inside bottom-right pane -->
          <rect x="18.1" y="17.7" width="6.9" height="3.5" rx="1.75" fill="black" />
          <!-- Solid knob inside right end of toggle cutout -->
          <circle cx="23.25" cy="19.45" r="1.22" fill="white" />
        </mask>
      </defs>
      <!-- 2x2 Window grid -->
      <rect x="5.6" y="3.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
      <rect x="16.6" y="3.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
      <rect x="5.6" y="14.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
      <rect
        x="16.6"
        y="14.6"
        width="9.8"
        height="9.8"
        rx="0.6"
        fill="currentColor"
        mask={`url(#${maskId})`}
      />
      <!-- Horizontal Deck bar -->
      <rect x="2.6" y="26.5" width="26.8" height="2.3" rx="0.5" fill="currentColor" />
    </svg>
  </span>
{:else}
  <svg
    width={size}
    height={size}
    viewBox="0 0 32 32"
    fill="none"
    class="shrink-0 {className}"
    aria-hidden="true"
  >
    <defs>
      <mask id={maskId}>
        <rect width="32" height="32" fill="white" />
        <rect x="18.1" y="17.7" width="6.9" height="3.5" rx="1.75" fill="black" />
        <circle cx="23.25" cy="19.45" r="1.22" fill="white" />
      </mask>
    </defs>
    <rect x="5.6" y="3.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
    <rect x="16.6" y="3.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
    <rect x="5.6" y="14.6" width="9.8" height="9.8" rx="0.6" fill="currentColor" />
    <rect
      x="16.6"
      y="14.6"
      width="9.8"
      height="9.8"
      rx="0.6"
      fill="currentColor"
      mask={`url(#${maskId})`}
    />
    <rect x="2.6" y="26.5" width="26.8" height="2.3" rx="0.5" fill="currentColor" />
  </svg>
{/if}
