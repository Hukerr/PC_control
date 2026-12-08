<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import {
    Clipboard,
    Copy,
    Eraser,
    Palette,
    Pipette,
    RefreshCw,
    Search,
    Square,
    Trash2,
    Type,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { ColorSampleResult, SystemFontEntry } from '../../lib/types';

  let { isSimple }: { isSimple: boolean } = $props();

  const HISTORY_KEY = 'windeck_color_history_v1';
  const MAX_HISTORY = 24;

  // Screen Color Picker (zero mouse hooks: live BitBlt 11x11 poll + Alt+C / F2 cross-window lock)
  let picking = $state(false);
  let sample = $state<ColorSampleResult | null>(null);
  let locked = $state<ColorSampleResult | null>(null);
  let colorHistory = $state<string[]>([]);
  let pickTimer: ReturnType<typeof setInterval> | null = null;
  let pickInflight = false;
  let hotkeyLatch = false;

  // Clipboard helper
  let clipBusy = $state(false);

  // System Font Previewer
  let fonts = $state<SystemFontEntry[]>([]);
  let fontsLoading = $state(false);
  let fontQuery = $state('');
  let fontFilter = $state<'all' | 'cjk' | 'mono' | 'latin'>('all');
  let previewText = $state('WinDeck 液态玻璃 · 0123456789 AaBbGg 清晰锐利');
  let previewSize = $state(24);
  let previewBold = $state(false);
  let previewItalic = $state(false);
  let showLimit = $state(48);

  let activeColor = $derived(picking ? (sample ?? locked) : (locked ?? sample));

  let filteredFonts = $derived.by(() => {
    const q = fontQuery.trim().toLowerCase();
    return fonts.filter((f) => {
      if (fontFilter === 'cjk' && !f.supportsCjk) return false;
      if (fontFilter === 'mono' && !f.isMonospace) return false;
      if (fontFilter === 'latin' && f.supportsCjk) return false;
      if (q && !f.family.toLowerCase().includes(q)) return false;
      return true;
    });
  });

  let visibleFonts = $derived(filteredFonts.slice(0, showLimit));

  function loadHistory() {
    try {
      const raw = window.localStorage.getItem(HISTORY_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          colorHistory = parsed
            .filter((x): x is string => typeof x === 'string' && /^#[0-9A-Fa-f]{6}$/.test(x))
            .slice(0, MAX_HISTORY);
        }
      }
    } catch {
      // ignore
    }
  }

  function saveHistory(hex: string) {
    const up = hex.toUpperCase();
    colorHistory = [up, ...colorHistory.filter((c) => c !== up)].slice(0, MAX_HISTORY);
    try {
      window.localStorage.setItem(HISTORY_KEY, JSON.stringify(colorHistory));
    } catch {
      // ignore
    }
  }

  function clearHistory() {
    colorHistory = [];
    try {
      window.localStorage.removeItem(HISTORY_KEY);
    } catch {
      // ignore
    }
  }

  async function copyVal(text: string, label?: string) {
    try {
      await navigator.clipboard.writeText(text);
      appStore.pushToast('ok', `已复制${label ? ` ${label}` : ''}：${text}`);
    } catch {
      appStore.pushToast('error', '写入剪贴板失败');
    }
  }

  function lockCurrent(s: ColorSampleResult, autoCopy = true) {
    locked = s;
    saveHistory(s.hex);
    stopPicker();
    if (autoCopy) {
      void copyVal(s.hex, 'HEX 色值');
    }
  }

  async function pollColor() {
    if (pickInflight || !appStore.inTauri) return;
    pickInflight = true;
    try {
      const res = await api.sampleCursorColor(5);
      sample = res;
      if (res.cancelKeyPressed) {
        stopPicker();
        appStore.pushToast('info', '已退出屏幕取色模式');
      } else if (res.captureHotkeyPressed && !hotkeyLatch) {
        hotkeyLatch = true;
        lockCurrent(res, true);
      } else if (!res.captureHotkeyPressed) {
        hotkeyLatch = false;
      }
    } catch (err) {
      stopPicker();
      appStore.pushToast('error', formatApiError(err));
    } finally {
      pickInflight = false;
    }
  }

  function startPicker() {
    if (!appStore.inTauri) return;
    stopPicker();
    picking = true;
    hotkeyLatch = false;
    void pollColor();
    pickTimer = setInterval(() => {
      void pollColor();
    }, 65);
  }

  function stopPicker() {
    picking = false;
    if (pickTimer) {
      clearInterval(pickTimer);
      pickTimer = null;
    }
  }

  function selectHistoryHex(hex: string) {
    const r = parseInt(hex.slice(1, 3), 16);
    const g = parseInt(hex.slice(3, 5), 16);
    const b = parseInt(hex.slice(5, 7), 16);
    const rf = r / 255;
    const gf = g / 255;
    const bf = b / 255;
    const max = Math.max(rf, gf, bf);
    const min = Math.min(rf, gf, bf);
    const d = max - min;
    const l = (max + min) / 2;
    let h = 0;
    let s = 0;
    if (d > 0) {
      s = d / (1 - Math.abs(2 * l - 1));
      if (max === rf) h = ((gf - bf) / d) % 6;
      else if (max === gf) h = (bf - rf) / d + 2;
      else h = (rf - gf) / d + 4;
      h = Math.round(h * 60);
      if (h < 0) h += 360;
    }
    const sv = max === 0 ? 0 : Math.round((d / max) * 100);
    const lum = 0.2126 * rf + 0.7152 * gf + 0.722 * bf;
    locked = {
      x: 0,
      y: 0,
      r,
      g,
      b,
      hex,
      rgbCss: `rgb(${r}, ${g}, ${b})`,
      hslCss: `hsl(${h % 360}, ${Math.round(s * 100)}%, ${Math.round(l * 100)}%)`,
      hsvCss: `hsv(${h % 360}, ${sv}%, ${Math.round(max * 100)}%)`,
      preferDarkText: lum > 0.55,
      gridSize: 0,
      pixels: [],
      captureHotkeyPressed: false,
      cancelKeyPressed: false,
    };
    void copyVal(hex, 'HEX');
  }

  async function doClipboard(mode: 'plain' | 'clear') {
    if (!appStore.inTauri || clipBusy) return;
    clipBusy = true;
    try {
      const res = await api.clipboardQuickAction(mode);
      appStore.pushToast(res.ok ? 'ok' : 'info', res.message);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      clipBusy = false;
    }
  }

  async function loadFonts(force = false) {
    if (!appStore.inTauri || fontsLoading) return;
    fontsLoading = true;
    try {
      fonts = await api.listSystemFonts(force);
    } catch (err) {
      appStore.pushToast('error', `读取系统字体失败：${formatApiError(err)}`);
    } finally {
      fontsLoading = false;
    }
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (!picking) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      stopPicker();
    } else if ((e.key === ' ' || e.key === 'Enter') && sample) {
      e.preventDefault();
      lockCurrent(sample, true);
    }
  }

  onMount(() => {
    loadHistory();
    void loadFonts(false);
  });

  onDestroy(() => {
    stopPicker();
  });
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div class="space-y-4">
  <!-- Top row: Screen Color Picker + Clipboard Quick Sanitizer -->
  <div class="grid gap-4 lg:grid-cols-3">
    <!-- Screen Color Picker (2 cols) -->
    <section class="lg:col-span-2 rounded-xl border border-border bg-panel p-4 space-y-3.5">
      <div class="flex flex-wrap items-start justify-between gap-2">
        <div class="min-w-[240px] flex-1 space-y-0.5">
          <div class="flex items-center gap-2">
            <Pipette size={15.5} class="text-accent" />
            <h3 class="text-[14px] font-semibold text-ink">
              {isSimple ? '屏幕取色器（跨多屏放大镜）' : '原生屏幕取色器 · PMv2 11×11 物理像素'}
            </h3>
            {#if picking}
              <span class="rounded-full border border-ok/40 bg-ok/12 px-2 py-0.5 text-[10.5px] font-medium text-ok">
                取色中 · 按 F2 或 Alt+C 锁定
              </span>
            {/if}
          </div>
          <p class="text-[11.5px] text-ink-subtle">
            零鼠标钩子，支持跨 5 屏 4K 任意窗口取色：移动鼠标到目标像素，按 <kbd class="rounded border border-border bg-surface px-1 font-mono text-[10px]">F2</kbd> 或 <kbd class="rounded border border-border bg-surface px-1 font-mono text-[10px]">Alt+C</kbd> 锁定并自动复制 HEX，<kbd class="rounded border border-border bg-surface px-1 font-mono text-[10px]">Esc</kbd> 取消。
          </p>
        </div>

        {#if picking}
          <button
            type="button"
            onclick={stopPicker}
            class="inline-flex items-center gap-1.5 rounded-lg bg-danger px-3 py-1.5 text-[12px] font-semibold text-white hover:opacity-90 cursor-pointer"
          >
            <Square size={12} /><span>停止取色</span>
          </button>
        {:else}
          <button
            type="button"
            onclick={startPicker}
            disabled={!appStore.inTauri}
            class="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-semibold text-accent-ink hover:opacity-90 disabled:opacity-50 cursor-pointer"
          >
            <Pipette size={13} /><span>开始取色</span>
          </button>
        {/if}
      </div>

      <div class="flex flex-wrap items-center gap-4">
        <!-- 11x11 Pixel Magnifier -->
        <div class="relative h-32 w-32 shrink-0 overflow-hidden rounded-xl border border-border-strong bg-surface shadow-xs">
          {#if activeColor && activeColor.pixels.length === activeColor.gridSize * activeColor.gridSize && activeColor.gridSize > 0}
            <div
              class="grid h-full w-full"
              style="grid-template-columns: repeat({activeColor.gridSize}, 1fr);"
            >
              {#each activeColor.pixels as px, idx}
                {@const center = Math.floor((activeColor.gridSize * activeColor.gridSize) / 2)}
                <div
                  style="background-color: {px};"
                  class={idx === center ? 'ring-2 ring-white outline-1 outline-black z-10' : ''}
                ></div>
              {/each}
            </div>
          {:else if activeColor}
            <div class="flex h-full w-full items-center justify-center" style="background-color: {activeColor.hex};">
              <span class="font-mono text-[12px] font-bold" style="color: {activeColor.preferDarkText ? '#111827' : '#ffffff'};">
                {activeColor.hex}
              </span>
            </div>
          {:else}
            <div class="flex h-full w-full flex-col items-center justify-center gap-1 text-[10.5px] text-ink-subtle">
              <Palette size={20} class="opacity-50" />
              <span>11×11 放大镜</span>
            </div>
          {/if}
        </div>

        <!-- Color values -->
        <div class="min-w-52 flex-1 space-y-2">
          <div class="flex items-center gap-2.5">
            <div
              class="flex h-9 w-24 shrink-0 items-center justify-center rounded-lg border border-border-strong font-mono text-[11.5px] font-bold shadow-xs"
              style="background-color: {activeColor?.hex ?? 'var(--bg-surface)'}; color: {activeColor ? (activeColor.preferDarkText ? '#111827' : '#ffffff') : 'var(--text-subtle)'};"
            >
              {activeColor?.hex ?? '#------'}
            </div>
            <div class="text-[11px] text-ink-subtle">
              {#if activeColor && (activeColor.x !== 0 || activeColor.y !== 0)}
                <div>物理坐标：<code class="font-mono text-ink">({activeColor.x}, {activeColor.y})</code></div>
              {/if}
              <div>
                对比度推荐：{activeColor ? (activeColor.preferDarkText ? '配深色文字' : '配白色文字') : '等待采样'}
              </div>
            </div>
          </div>

          <div class="grid gap-1.5 sm:grid-cols-2">
            {#each [
              { label: 'HEX', val: activeColor?.hex ?? '—' },
              { label: 'RGB', val: activeColor?.rgbCss ?? '—' },
              { label: 'HSL', val: activeColor?.hslCss ?? '—' },
              { label: 'HSV', val: activeColor?.hsvCss ?? '—' },
            ] as row (row.label)}
              <button
                type="button"
                disabled={!activeColor}
                onclick={() => activeColor && void copyVal(row.val, row.label)}
                class="flex items-center justify-between gap-2 rounded-lg border border-border bg-surface/60 px-2.5 py-1.5 text-left font-mono text-[11px] text-ink hover:border-accent disabled:opacity-50 cursor-pointer"
              >
                <span class="truncate"><span class="mr-1.5 text-ink-subtle">{row.label}</span>{row.val}</span>
                <Copy size={11} class="shrink-0 text-ink-subtle" />
              </button>
            {/each}
          </div>
        </div>
      </div>

      <!-- Recent Swatches -->
      {#if colorHistory.length > 0}
        <div class="space-y-1.5 border-t border-border/60 pt-2.5">
          <div class="flex items-center justify-between text-[11px] text-ink-subtle">
            <span>最近取色记录（点击复制 HEX）</span>
            <button
              type="button"
              onclick={clearHistory}
              class="inline-flex items-center gap-1 hover:text-danger cursor-pointer"
            >
              <Trash2 size={11} /><span>清空</span>
            </button>
          </div>
          <div class="flex flex-wrap gap-1.5">
            {#each colorHistory as hex (hex)}
              <button
                type="button"
                onclick={() => selectHistoryHex(hex)}
                title={hex}
                class="group flex items-center gap-1 rounded-md border border-border bg-surface/60 px-1.5 py-1 font-mono text-[10px] text-ink hover:border-accent cursor-pointer"
              >
                <span class="inline-block h-3.5 w-3.5 rounded-xs border border-black/15" style="background-color: {hex};"></span>
                <span>{hex}</span>
              </button>
            {/each}
          </div>
        </div>
      {/if}
    </section>

    <!-- Clipboard Quick Sanitizer (1 col) -->
    <section class="rounded-xl border border-border bg-panel p-4 flex flex-col justify-between gap-3">
      <div class="space-y-1">
        <div class="flex items-center gap-2">
          <Clipboard size={15.5} class="text-accent" />
          <h3 class="text-[14px] font-semibold text-ink">剪贴板急救</h3>
        </div>
        <p class="text-[11.5px] leading-relaxed text-ink-subtle">
          从网页/Word 复制带底色字号的文本时，一键剥离富文本格式为纯文本；复制完密码或 API Key 后一键清空防误粘贴。
        </p>
      </div>

      <div class="space-y-2">
        <button
          type="button"
          onclick={() => void doClipboard('plain')}
          disabled={clipBusy || !appStore.inTauri}
          class="flex w-full items-center justify-center gap-2 rounded-lg border border-border bg-surface px-3 py-2.5 text-[12.5px] font-medium text-ink hover:border-accent disabled:opacity-50 cursor-pointer"
        >
          <Type size={14} class="text-accent" />
          <span>转为纯文本（去除富文本格式）</span>
        </button>
        <button
          type="button"
          onclick={() => void doClipboard('clear')}
          disabled={clipBusy || !appStore.inTauri}
          class="flex w-full items-center justify-center gap-2 rounded-lg border border-danger/35 bg-danger/10 px-3 py-2.5 text-[12.5px] font-medium text-danger hover:bg-danger/18 disabled:opacity-50 cursor-pointer"
        >
          <Eraser size={14} />
          <span>立即清空系统剪贴板</span>
        </button>
      </div>

      <p class="text-[10.5px] text-ink-subtle">
        注：按需调用原生 Win32 Clipboard API，不常驻监听、不记录你的剪贴板历史。
      </p>
    </section>
  </div>

  <!-- System Font Previewer (WinFontsView style) -->
  <section class="rounded-xl border border-border bg-panel p-4 space-y-3.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <div class="flex items-center gap-2">
          <Type size={15.5} class="text-accent" />
          <h3 class="text-[14px] font-semibold text-ink">
            系统字体预览表（{filteredFonts.length} / {fonts.length} 款）
          </h3>
        </div>
        <p class="mt-0.5 text-[11.5px] text-ink-subtle">
          原生 GDI <code class="font-mono text-[11px]">EnumFontFamiliesExW</code> 枚举本机已安装字体，输入任意示例文字即时对比字形，一键复制 CSS <code class="font-mono text-[11px]">font-family</code>。
        </p>
      </div>
      <button
        type="button"
        onclick={() => void loadFonts(true)}
        disabled={fontsLoading || !appStore.inTauri}
        class="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[11.5px] text-ink-muted hover:text-ink cursor-pointer"
      >
        <RefreshCw size={12.5} class={fontsLoading ? 'animate-spin' : ''} />
        <span>刷新字体</span>
      </button>
    </div>

    <!-- Controls -->
    <div class="space-y-2.5 rounded-xl border border-border bg-surface/45 p-3">
      <div class="flex flex-wrap items-center gap-2">
        <div class="relative min-w-44 flex-1">
          <Search size={13} class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-ink-subtle" />
          <input
            bind:value={fontQuery}
            oninput={() => (showLimit = 48)}
            placeholder="搜索字体名（如 MiSans、Cascadia、Segoe、微软雅黑…）"
            class="w-full rounded-lg border border-border bg-panel py-1.5 pr-3 pl-8 text-[12px] text-ink outline-none focus:border-accent"
          />
        </div>
        <div class="flex flex-wrap gap-1">
          {#each [
            { id: 'all', label: '全部' },
            { id: 'cjk', label: '支持中文/CJK' },
            { id: 'mono', label: '等宽编程' },
            { id: 'latin', label: '西文/符号' },
          ] as f (f.id)}
            <button
              type="button"
              onclick={() => {
                fontFilter = f.id as typeof fontFilter;
                showLimit = 48;
              }}
              class="rounded-md px-2.5 py-1 text-[11px] cursor-pointer {fontFilter === f.id
                ? 'bg-accent text-accent-ink font-medium'
                : 'border border-border bg-panel text-ink-muted hover:text-ink'}"
            >
              {f.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-3">
        <input
          bind:value={previewText}
          placeholder="输入自定义预览文字…"
          class="min-w-60 flex-1 rounded-lg border border-border bg-panel px-3 py-1.5 text-[12px] text-ink outline-none focus:border-accent"
        />
        <div class="flex items-center gap-2 text-[11px] text-ink-muted">
          <span class="font-mono tabular-nums">{previewSize}px</span>
          <input
            type="range"
            min="14"
            max="44"
            bind:value={previewSize}
            class="w-24 accent-accent cursor-pointer"
          />
        </div>
        <div class="flex items-center gap-1">
          <button
            type="button"
            onclick={() => (previewBold = !previewBold)}
            class="rounded-md border px-2 py-1 text-[11px] font-bold cursor-pointer {previewBold
              ? 'border-accent bg-accent-soft text-accent'
              : 'border-border bg-panel text-ink-muted hover:text-ink'}"
            title="粗体预览"
          >
            B
          </button>
          <button
            type="button"
            onclick={() => (previewItalic = !previewItalic)}
            class="rounded-md border px-2 py-1 text-[11px] italic cursor-pointer {previewItalic
              ? 'border-accent bg-accent-soft text-accent'
              : 'border-border bg-panel text-ink-muted hover:text-ink'}"
            title="斜体预览"
          >
            I
          </button>
        </div>
      </div>
    </div>

    <!-- Font cards -->
    {#if fontsLoading && fonts.length === 0}
      <div class="py-10 text-center text-[12.5px] text-ink-subtle">正在枚举系统已安装字体…</div>
    {:else if visibleFonts.length === 0}
      <div class="rounded-lg border border-dashed border-border bg-surface/30 py-8 text-center text-[12px] text-ink-subtle">
        未找到匹配的已安装字体。
      </div>
    {:else}
      <div class="grid gap-2.5 md:grid-cols-2">
        {#each visibleFonts as f (f.family)}
          <div class="rounded-xl border border-border bg-surface/40 px-3.5 py-2.5 space-y-1.5 hover:border-border-strong transition-colors">
            <div class="flex items-center justify-between gap-2">
              <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate text-[12px] font-semibold text-ink" title={f.family}>{f.family}</span>
                {#if f.supportsCjk}
                  <span class="shrink-0 rounded bg-accent-soft px-1.5 py-0.5 text-[9.5px] font-medium text-accent">CJK</span>
                {/if}
                {#if f.isMonospace}
                  <span class="shrink-0 rounded bg-ok/15 px-1.5 py-0.5 text-[9.5px] font-medium text-ok">等宽</span>
                {/if}
                {#if !isSimple}
                  <span class="shrink-0 text-[9.5px] text-ink-subtle">{f.fontType}</span>
                {/if}
              </div>
              <button
                type="button"
                onclick={() => void copyVal(`font-family: "${f.family}", sans-serif;`, 'CSS')}
                class="shrink-0 inline-flex items-center gap-1 rounded border border-border bg-panel px-1.5 py-0.5 text-[10px] text-ink-muted hover:border-accent hover:text-ink cursor-pointer"
                title="复制 CSS font-family"
              >
                <Copy size={10} /><span>CSS</span>
              </button>
            </div>
            <div
              class="overflow-hidden text-ellipsis whitespace-nowrap leading-snug text-ink"
              style="font-family: '{f.family}', sans-serif; font-size: {previewSize}px; font-weight: {previewBold ? 700 : 400}; font-style: {previewItalic ? 'italic' : 'normal'};"
            >
              {previewText || f.family}
            </div>
          </div>
        {/each}
      </div>

      {#if filteredFonts.length > visibleFonts.length}
        <div class="flex justify-center pt-1">
          <button
            type="button"
            onclick={() => (showLimit += 60)}
            class="rounded-lg border border-border bg-surface px-4 py-1.5 text-[12px] text-ink-muted hover:border-accent hover:text-ink cursor-pointer"
          >
            加载更多字体（剩余 {filteredFonts.length - visibleFonts.length} 款）
          </button>
        </div>
      {/if}
    {/if}
  </section>
</div>
