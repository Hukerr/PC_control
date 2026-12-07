<script lang="ts">
  import { onDestroy } from 'svelte';
  import { Keyboard, Maximize, Monitor, RotateCcw } from 'lucide-svelte';

  interface Props {
    mode: 'screentest' | 'keyboard';
  }

  let { mode }: Props = $props();

  // ==================== Screen Dead-Pixel & Backlight Test ====================
  interface Pattern {
    id: string;
    label: string;
    desc: string;
    style: string;
    darkText?: boolean;
  }

  const patterns: Pattern[] = [
    { id: 'black', label: '纯黑（查漏光 / 亮点）', desc: '全黑画面下重点观察四角漏光与常亮亮点', style: 'background:#000000' },
    { id: 'white', label: '纯白（查暗点 / 偏色）', desc: '全白画面下观察坏点、阴阳屏与发黄发红', style: 'background:#ffffff', darkText: true },
    { id: 'red', label: '纯红（查红色子像素）', desc: '检查红色通道是否有不亮的黑点', style: 'background:#ff0000' },
    { id: 'green', label: '纯绿（查绿色子像素）', desc: '人眼对绿色最敏感，最易发现坏点', style: 'background:#00ff00', darkText: true },
    { id: 'blue', label: '纯蓝（查蓝色子像素）', desc: '检查蓝色通道是否均匀', style: 'background:#0000ff' },
    { id: 'gray50', label: '50% 中灰（查脏屏 / 均匀度）', desc: 'OLED/IPS 检查灰阶均匀性与垂直条纹', style: 'background:#808080' },
    {
      id: 'gradient',
      label: '灰阶渐变（查色阶断层）',
      desc: '观察从纯黑到纯白是否平滑过渡无明显竖纹',
      style: 'background:linear-gradient(90deg,#000 0%,#fff 100%)',
    },
    {
      id: 'rgb_grad',
      label: 'RGB 彩虹渐变（查色深）',
      desc: '检查 8bit/10bit 色彩过渡是否自然',
      style: 'background:linear-gradient(90deg,#ff0000,#ffff00,#00ff00,#00ffff,#0000ff,#ff00ff,#ff0000)',
    },
    {
      id: 'grid',
      label: '几何网格（查清晰度 / 畸变）',
      desc: '检查像素对齐、锐度与边缘显示是否完整',
      style: 'background-color:#111;background-image:linear-gradient(#ffffff30 1px,transparent 1px),linear-gradient(90deg,#ffffff30 1px,transparent 1px);background-size:40px 40px',
    },
  ];

  let fsActive = $state(false);
  let patternIdx = $state(0);
  let showHint = $state(true);
  let overlayEl = $state<HTMLDivElement | null>(null);

  async function launchScreenTest(idx = 0) {
    patternIdx = idx;
    fsActive = true;
    showHint = true;
    queueMicrotask(async () => {
      try {
        await overlayEl?.requestFullscreen();
      } catch {
        // Fallback to fixed inset-0 full-window overlay
      }
    });
  }

  function exitScreenTest() {
    fsActive = false;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    }
  }

  function nextPattern(delta = 1) {
    patternIdx = (patternIdx + delta + patterns.length) % patterns.length;
  }

  // ==================== Interactive Keyboard Test ====================
  interface KeyDef {
    code: string;
    label: string;
    w?: number; // flex weight (1 = 1u)
  }

  const mainRows: KeyDef[][] = [
    [
      { code: 'Escape', label: 'Esc', w: 1.1 },
      { code: 'F1', label: 'F1' },
      { code: 'F2', label: 'F2' },
      { code: 'F3', label: 'F3' },
      { code: 'F4', label: 'F4' },
      { code: 'F5', label: 'F5' },
      { code: 'F6', label: 'F6' },
      { code: 'F7', label: 'F7' },
      { code: 'F8', label: 'F8' },
      { code: 'F9', label: 'F9' },
      { code: 'F10', label: 'F10' },
      { code: 'F11', label: 'F11' },
      { code: 'F12', label: 'F12' },
    ],
    [
      { code: 'Backquote', label: '`' },
      { code: 'Digit1', label: '1' },
      { code: 'Digit2', label: '2' },
      { code: 'Digit3', label: '3' },
      { code: 'Digit4', label: '4' },
      { code: 'Digit5', label: '5' },
      { code: 'Digit6', label: '6' },
      { code: 'Digit7', label: '7' },
      { code: 'Digit8', label: '8' },
      { code: 'Digit9', label: '9' },
      { code: 'Digit0', label: '0' },
      { code: 'Minus', label: '-' },
      { code: 'Equal', label: '=' },
      { code: 'Backspace', label: '⌫', w: 2 },
    ],
    [
      { code: 'Tab', label: 'Tab', w: 1.5 },
      { code: 'KeyQ', label: 'Q' },
      { code: 'KeyW', label: 'W' },
      { code: 'KeyE', label: 'E' },
      { code: 'KeyR', label: 'R' },
      { code: 'KeyT', label: 'T' },
      { code: 'KeyY', label: 'Y' },
      { code: 'KeyU', label: 'U' },
      { code: 'KeyI', label: 'I' },
      { code: 'KeyO', label: 'O' },
      { code: 'KeyP', label: 'P' },
      { code: 'BracketLeft', label: '[' },
      { code: 'BracketRight', label: ']' },
      { code: 'Backslash', label: '\\', w: 1.5 },
    ],
    [
      { code: 'CapsLock', label: 'Caps', w: 1.8 },
      { code: 'KeyA', label: 'A' },
      { code: 'KeyS', label: 'S' },
      { code: 'KeyD', label: 'D' },
      { code: 'KeyF', label: 'F' },
      { code: 'KeyG', label: 'G' },
      { code: 'KeyH', label: 'H' },
      { code: 'KeyJ', label: 'J' },
      { code: 'KeyK', label: 'K' },
      { code: 'KeyL', label: 'L' },
      { code: 'Semicolon', label: ';' },
      { code: 'Quote', label: "'" },
      { code: 'Enter', label: 'Enter', w: 2.2 },
    ],
    [
      { code: 'ShiftLeft', label: 'L-Shift', w: 2.3 },
      { code: 'KeyZ', label: 'Z' },
      { code: 'KeyX', label: 'X' },
      { code: 'KeyC', label: 'C' },
      { code: 'KeyV', label: 'V' },
      { code: 'KeyB', label: 'B' },
      { code: 'KeyN', label: 'N' },
      { code: 'KeyM', label: 'M' },
      { code: 'Comma', label: ',' },
      { code: 'Period', label: '.' },
      { code: 'Slash', label: '/' },
      { code: 'ShiftRight', label: 'R-Shift', w: 2.7 },
    ],
    [
      { code: 'ControlLeft', label: 'L-Ctrl', w: 1.3 },
      { code: 'MetaLeft', label: 'L-Win', w: 1.2 },
      { code: 'AltLeft', label: 'L-Alt', w: 1.2 },
      { code: 'Space', label: 'Space', w: 5.8 },
      { code: 'AltRight', label: 'R-Alt', w: 1.2 },
      { code: 'MetaRight', label: 'R-Win', w: 1.1 },
      { code: 'ContextMenu', label: 'Menu', w: 1.1 },
      { code: 'ControlRight', label: 'R-Ctrl', w: 1.3 },
    ],
  ];

  const navKeys: KeyDef[][] = [
    [
      { code: 'Insert', label: 'Ins' },
      { code: 'Home', label: 'Home' },
      { code: 'PageUp', label: 'PgUp' },
    ],
    [
      { code: 'Delete', label: 'Del' },
      { code: 'End', label: 'End' },
      { code: 'PageDown', label: 'PgDn' },
    ],
    [
      { code: 'ArrowLeft', label: '←' },
      { code: 'ArrowUp', label: '↑' },
      { code: 'ArrowDown', label: '↓' },
      { code: 'ArrowRight', label: '→' },
    ],
  ];

  const numpadRows: KeyDef[][] = [
    [
      { code: 'NumLock', label: 'Num' },
      { code: 'NumpadDivide', label: '/' },
      { code: 'NumpadMultiply', label: '*' },
      { code: 'NumpadSubtract', label: '-' },
    ],
    [
      { code: 'Numpad7', label: '7' },
      { code: 'Numpad8', label: '8' },
      { code: 'Numpad9', label: '9' },
      { code: 'NumpadAdd', label: '+' },
    ],
    [
      { code: 'Numpad4', label: '4' },
      { code: 'Numpad5', label: '5' },
      { code: 'Numpad6', label: '6' },
      { code: 'NumpadDecimal', label: '.' },
    ],
    [
      { code: 'Numpad1', label: '1' },
      { code: 'Numpad2', label: '2' },
      { code: 'Numpad3', label: '3' },
      { code: 'Numpad0', label: '0' },
    ],
    [{ code: 'NumpadEnter', label: 'Num Enter', w: 4 }],
  ];

  let showNumpad = $state(true);
  let pressed = $state<Record<string, boolean>>({});
  let tested = $state<Record<string, boolean>>({});
  let lastEvent = $state('按下键盘任意键开始检测…');
  let maxSimultaneous = $state(0);
  let totalPresses = $state(0);

  let activeCount = $derived(Object.values(pressed).filter(Boolean).length);
  let testedCount = $derived(Object.values(tested).filter(Boolean).length);

  function handleWindowKeyDown(e: KeyboardEvent) {
    if (fsActive) {
      if (e.key === 'Escape') {
        e.preventDefault();
        exitScreenTest();
      } else if (e.key === 'ArrowRight' || e.key === ' ' || e.key === 'Enter') {
        e.preventDefault();
        nextPattern(1);
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        nextPattern(-1);
      } else if (e.key.toLowerCase() === 'h') {
        showHint = !showHint;
      }
      return;
    }
    if (mode !== 'keyboard') return;
    // Don't hijack Ctrl+K global palette
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') return;
    e.preventDefault();
    const code = e.code || e.key;
    if (!pressed[code]) {
      totalPresses += 1;
    }
    const nextPressed = { ...pressed, [code]: true };
    pressed = nextPressed;
    tested = { ...tested, [code]: true };
    const sim = Object.values(nextPressed).filter(Boolean).length;
    if (sim > maxSimultaneous) maxSimultaneous = sim;
    lastEvent = `code: ${code}  |  key: "${e.key}"  |  keyCode: ${e.keyCode}`;
  }

  function handleWindowKeyUp(e: KeyboardEvent) {
    if (mode !== 'keyboard') return;
    const code = e.code || e.key;
    if (pressed[code]) {
      const next = { ...pressed };
      delete next[code];
      pressed = next;
    }
  }

  function resetKeyboard() {
    pressed = {};
    tested = {};
    maxSimultaneous = 0;
    totalPresses = 0;
    lastEvent = '已重置，请按下键盘任意键…';
  }

  function onFsChange() {
    if (!document.fullscreenElement && fsActive) {
      fsActive = false;
    }
  }

  $effect(() => {
    window.addEventListener('keydown', handleWindowKeyDown);
    window.addEventListener('keyup', handleWindowKeyUp);
    document.addEventListener('fullscreenchange', onFsChange);
    return () => {
      window.removeEventListener('keydown', handleWindowKeyDown);
      window.removeEventListener('keyup', handleWindowKeyUp);
      document.removeEventListener('fullscreenchange', onFsChange);
    };
  });

  onDestroy(() => {
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    }
  });
</script>

{#if mode === 'screentest'}
  <div class="rounded-xl border border-border bg-panel p-4 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h3 class="flex items-center gap-2 text-[14.5px] font-semibold text-ink">
          <Monitor size={15} class="text-accent" />
          显示器坏点 / 漏光 / 色阶全屏检测
        </h3>
        <p class="text-[12px] text-ink-subtle">
          纯本地渲染、零外部依赖。进入全屏后<strong>单击鼠标 / 空格 / 方向键</strong>切换图案，按 <strong>H</strong> 隐藏提示，按 <strong>Esc</strong> 退出。
        </p>
      </div>
      <button
        type="button"
        onclick={() => void launchScreenTest(0)}
        class="flex items-center gap-1.5 rounded-lg bg-accent px-4 py-2 text-[12.5px] font-medium text-white hover:opacity-90 cursor-pointer"
      >
        <Maximize size={14} />
        <span>开始全屏轮播检测</span>
      </button>
    </div>

    <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {#each patterns as p, i (p.id)}
        <button
          type="button"
          onclick={() => void launchScreenTest(i)}
          class="group overflow-hidden rounded-xl border border-border bg-surface text-left transition-all hover:border-accent hover:shadow-xs cursor-pointer"
        >
          <div class="h-20 w-full border-b border-border" style={p.style}></div>
          <div class="p-3">
            <div class="text-[13px] font-medium text-ink group-hover:text-accent">{p.label}</div>
            <p class="mt-0.5 text-[11.5px] text-ink-subtle">{p.desc}</p>
          </div>
        </button>
      {/each}
    </div>
  </div>
{:else}
  <div class="rounded-xl border border-border bg-panel p-4 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h3 class="flex items-center gap-2 text-[14.5px] font-semibold text-ink">
          <Keyboard size={15} class="text-accent" />
          键盘按键触发与无冲测试
        </h3>
        <p class="text-[12px] text-ink-subtle">
          实时区分左右 Shift / Ctrl / Alt / Win 键。<span class="text-accent font-medium">蓝色</span>=正在按下，<span class="text-ok font-medium">绿色</span>=已触发正常。
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={() => (showNumpad = !showNumpad)}
          class="rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          {showNumpad ? '隐藏小键盘' : '显示小键盘'}
        </button>
        <button
          type="button"
          onclick={resetKeyboard}
          class="flex items-center gap-1 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] text-ink hover:border-accent cursor-pointer"
        >
          <RotateCcw size={13} />
          <span>清空记录</span>
        </button>
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-surface/60 px-3.5 py-2 text-[12px]">
      <code class="font-mono text-ink">{lastEvent}</code>
      <div class="flex items-center gap-4 text-ink-muted">
        <span>已测键：<strong class="text-ok font-mono">{testedCount}</strong></span>
        <span>当前按住：<strong class="text-accent font-mono">{activeCount}</strong></span>
        <span>最高同时无冲：<strong class="text-ink font-mono">{maxSimultaneous} 键</strong></span>
        <span>累计敲击：<strong class="text-ink font-mono">{totalPresses}</strong></span>
      </div>
    </div>

    <div class="flex flex-wrap gap-3 overflow-x-auto pb-1 select-none">
      <!-- Main 60%/TKL block -->
      <div class="min-w-[540px] flex-1 space-y-1.5">
        {#each mainRows as row}
          <div class="flex gap-1.5">
            {#each row as k (k.code)}
              {@const isDown = !!pressed[k.code]}
              {@const isHit = !!tested[k.code]}
              <div
                style="flex: {k.w ?? 1} 1 0%"
                class="flex h-10 items-center justify-center rounded-md border text-[11px] font-medium transition-colors {isDown
                  ? 'border-accent bg-accent text-white shadow-xs scale-[0.97]'
                  : isHit
                    ? 'border-ok/50 bg-ok/15 text-ok'
                    : 'border-border bg-surface text-ink-muted'}"
              >
                {k.label}
              </div>
            {/each}
          </div>
        {/each}
      </div>

      <!-- Nav / Arrows -->
      <div class="w-40 shrink-0 space-y-1.5">
        {#each navKeys as row}
          <div class="flex gap-1.5">
            {#each row as k (k.code)}
              {@const isDown = !!pressed[k.code]}
              {@const isHit = !!tested[k.code]}
              <div
                class="flex h-10 flex-1 items-center justify-center rounded-md border text-[10.5px] font-medium {isDown
                  ? 'border-accent bg-accent text-white'
                  : isHit
                    ? 'border-ok/50 bg-ok/15 text-ok'
                    : 'border-border bg-surface text-ink-muted'}"
              >
                {k.label}
              </div>
            {/each}
          </div>
        {/each}
      </div>

      <!-- Numpad -->
      {#if showNumpad}
        <div class="w-44 shrink-0 space-y-1.5">
          {#each numpadRows as row}
            <div class="flex gap-1.5">
              {#each row as k (k.code)}
                {@const isDown = !!pressed[k.code]}
                {@const isHit = !!tested[k.code]}
                <div
                  style="flex: {k.w ?? 1} 1 0%"
                  class="flex h-10 items-center justify-center rounded-md border text-[10.5px] font-medium {isDown
                    ? 'border-accent bg-accent text-white'
                    : isHit
                      ? 'border-ok/50 bg-ok/15 text-ok'
                      : 'border-border bg-surface text-ink-muted'}"
                >
                  {k.label}
                </div>
              {/each}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
{/if}

<!-- Fullscreen Pattern Overlay -->
{#if fsActive}
  {@const cur = patterns[patternIdx]}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    bind:this={overlayEl}
    role="button"
    tabindex="0"
    aria-label="屏幕坏点检测全屏画布，点击切换下一张，右键或 Esc 退出"
    onclick={() => nextPattern(1)}
    oncontextmenu={(e) => {
      e.preventDefault();
      exitScreenTest();
    }}
    class="fixed inset-0 z-[100] cursor-pointer select-none"
    style={cur.style}
  >
    {#if showHint}
      <div
        class="pointer-events-none fixed bottom-8 left-1/2 -translate-x-1/2 rounded-full px-5 py-2 text-[12.5px] font-medium shadow-lg backdrop-blur-md {cur.darkText
          ? 'bg-black/75 text-white'
          : 'bg-white/18 text-white ring-1 ring-white/25'}"
      >
        ({patternIdx + 1}/{patterns.length}) {cur.label} · 左键/空格切下一张 · H 隐藏提示 · 右键/Esc 退出
      </div>
    {/if}
  </div>
{/if}
