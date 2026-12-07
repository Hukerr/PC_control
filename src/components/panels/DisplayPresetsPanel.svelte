<script lang="ts">
  import {
    BookmarkPlus,
    Check,
    CheckCircle2,
    Pencil,
    Play,
    RefreshCw,
    Save,
    SlidersHorizontal,
    Trash2,
    X,
  } from 'lucide-svelte';
  import type { DisplayLayoutPreset, DisplayPresetEntry, MonitorInfo } from '../../lib/types';

  interface Props {
    monitors: MonitorInfo[];
    presets: DisplayLayoutPreset[];
    isSimple: boolean;
    busy: boolean;
    onSaveCurrent: (name: string) => Promise<boolean>;
    onSaveSubset: (name: string, selectedKeys: string[], primaryKey: string | null) => Promise<boolean>;
    onOverwritePreset: (preset: DisplayLayoutPreset) => Promise<void>;
    onRenamePreset: (preset: DisplayLayoutPreset, newName: string) => Promise<boolean>;
    onApplyPreset: (preset: DisplayLayoutPreset) => Promise<void>;
    onDeletePreset: (preset: DisplayLayoutPreset) => Promise<void>;
  }

  let {
    monitors,
    presets,
    isSimple,
    busy,
    onSaveCurrent,
    onSaveSubset,
    onOverwritePreset,
    onRenamePreset,
    onApplyPreset,
    onDeletePreset,
  }: Props = $props();

  let quickName = $state('');
  let showSubsetBuilder = $state(false);
  let subsetName = $state('');
  let subsetChecked = $state<Record<string, boolean>>({});
  let subsetPrimary = $state<string>('');

  let editingId = $state<string | null>(null);
  let editingName = $state('');

  const nameSuggestions = [
    '日常全屏办公',
    '打游戏 · 纯主屏',
    '游戏 + 攻略双屏',
    '观影 / 休息模式',
  ];

  let activeCount = $derived(monitors.filter((m) => m.attached).length);
  let offCount = $derived(monitors.filter((m) => !m.attached).length);

  function openSubsetBuilder() {
    const next: Record<string, boolean> = {};
    let pri = '';
    for (const m of monitors) {
      next[m.monitorKey] = m.attached;
      if (m.attached && m.isPrimary) pri = m.monitorKey;
    }
    if (!pri) {
      pri = monitors.find((m) => m.attached)?.monitorKey ?? monitors[0]?.monitorKey ?? '';
    }
    subsetChecked = next;
    subsetPrimary = pri;
    if (!subsetName.trim()) {
      subsetName = '打游戏 · 精简屏幕';
    }
    showSubsetBuilder = true;
  }

  function keepOnlyPrimaryPresetDraft() {
    const pri = monitors.find((m) => m.attached && m.isPrimary) ?? monitors[0];
    if (!pri) return;
    const next: Record<string, boolean> = {};
    for (const m of monitors) {
      next[m.monitorKey] = m.monitorKey === pri.monitorKey;
    }
    subsetChecked = next;
    subsetPrimary = pri.monitorKey;
    subsetName = '打游戏 · 纯主屏';
  }

  function selectAllSubset() {
    const next: Record<string, boolean> = {};
    for (const m of monitors) next[m.monitorKey] = true;
    subsetChecked = next;
  }

  let subsetSelectedKeys = $derived(
    monitors.filter((m) => subsetChecked[m.monitorKey]).map((m) => m.monitorKey),
  );

  function toggleSubsetKey(key: string) {
    const next = !subsetChecked[key];
    subsetChecked = { ...subsetChecked, [key]: next };
    if (!next && subsetPrimary === key) {
      const fallback = monitors.find((m) => m.monitorKey !== key && subsetChecked[m.monitorKey]);
      subsetPrimary = fallback?.monitorKey ?? '';
    } else if (next && !subsetPrimary) {
      subsetPrimary = key;
    }
  }

  async function submitQuickSave() {
    const clean = quickName.trim();
    if (!clean) return;
    const ok = await onSaveCurrent(clean);
    if (ok) quickName = '';
  }

  async function submitSubsetSave() {
    const clean = subsetName.trim();
    if (!clean || subsetSelectedKeys.length === 0) return;
    const pri = subsetSelectedKeys.includes(subsetPrimary)
      ? subsetPrimary
      : subsetSelectedKeys[0];
    const ok = await onSaveSubset(clean, subsetSelectedKeys, pri);
    if (ok) {
      subsetName = '';
      showSubsetBuilder = false;
    }
  }

  function startRename(p: DisplayLayoutPreset) {
    editingId = p.id;
    editingName = p.name;
  }

  async function confirmRename(p: DisplayLayoutPreset) {
    const clean = editingName.trim();
    if (!clean) return;
    if (clean === p.name) {
      editingId = null;
      return;
    }
    const ok = await onRenamePreset(p, clean);
    if (ok) editingId = null;
  }

  function entryMatchesMonitor(e: DisplayPresetEntry, m: MonitorInfo): boolean {
    if (e.monitorDevicePath && m.monitorDevicePath) {
      return e.monitorDevicePath.toLowerCase() === m.monitorDevicePath.toLowerCase();
    }
    if (e.monitorKey && m.monitorKey) {
      return e.monitorKey.toLowerCase() === m.monitorKey.toLowerCase();
    }
    if (e.adapterDevicePath && m.adapterDevicePath && e.targetId > 0) {
      return (
        e.targetId === m.targetId &&
        e.adapterDevicePath.toLowerCase() === m.adapterDevicePath.toLowerCase()
      );
    }
    return !!e.deviceName && e.deviceName.toLowerCase() === m.deviceName.toLowerCase();
  }

  function isPresetActiveNow(p: DisplayLayoutPreset): boolean {
    const liveActive = monitors.filter((m) => m.attached);
    const savedOn = p.monitors.filter((e) => e.enabled !== false);
    if (liveActive.length === 0 || liveActive.length !== savedOn.length) return false;
    const used = new Set<string>();
    for (const e of savedOn) {
      const m = liveActive.find((x) => !used.has(x.monitorKey) && entryMatchesMonitor(e, x));
      if (!m) return false;
      used.add(m.monitorKey);
      if (e.isPrimary !== m.isPrimary) return false;
      if (Math.abs(e.posX - m.posX) > 4 || Math.abs(e.posY - m.posY) > 4) return false;
    }
    return true;
  }

  interface MiniBox {
    id: string;
    x: number;
    y: number;
    w: number;
    h: number;
    enabled: boolean;
    isPrimary: boolean;
    label: string;
  }

  function buildMiniBoxes(entries: DisplayPresetEntry[]): MiniBox[] {
    const drawable = entries.filter((e) => (e.width || 0) > 0 && (e.height || 0) > 0);
    if (drawable.length === 0) return [];
    const W = 160;
    const H = 64;
    const PAD = 6;
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const e of drawable) {
      minX = Math.min(minX, e.posX);
      minY = Math.min(minY, e.posY);
      maxX = Math.max(maxX, e.posX + e.width);
      maxY = Math.max(maxY, e.posY + e.height);
    }
    const spanW = Math.max(maxX - minX, 1);
    const spanH = Math.max(maxY - minY, 1);
    const scale = Math.min((W - PAD * 2) / spanW, (H - PAD * 2) / spanH);
    const ox = (W - spanW * scale) / 2;
    const oy = (H - spanH * scale) / 2;

    // Sort disabled ghosts first so active screens always paint cleanly on top.
    const sorted = [...drawable].sort((a, b) => Number(a.enabled) - Number(b.enabled));
    return sorted.map((e, i) => ({
      id: `${e.monitorKey || e.deviceName}-${i}`,
      x: ox + (e.posX - minX) * scale + 0.8,
      y: oy + (e.posY - minY) * scale + 0.8,
      w: Math.max(e.width * scale - 1.6, 6),
      h: Math.max(e.height * scale - 1.6, 5),
      enabled: e.enabled !== false,
      isPrimary: e.enabled !== false && e.isPrimary,
      label: e.enabled !== false && e.displayNumber > 0 ? String(e.displayNumber) : '',
    }));
  }

  function formatSavedTime(iso: string | null | undefined): string {
    if (!iso) return '';
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return '';
    const mm = String(d.getMonth() + 1).padStart(2, '0');
    const dd = String(d.getDate()).padStart(2, '0');
    const hh = String(d.getHours()).padStart(2, '0');
    const mi = String(d.getMinutes()).padStart(2, '0');
    return `${mm}-${dd} ${hh}:${mi}`;
  }
</script>

<section class="rounded-xl border border-border bg-panel p-5 space-y-4">
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="space-y-0.5">
      <div class="flex items-center gap-2">
        <Save size={16} class="text-accent" />
        <h3 class="text-[14.5px] font-semibold text-ink">屏幕布局存档 · 一键切换</h3>
        {#if presets.length > 0}
          <span class="rounded-full bg-surface px-2 py-0.5 font-mono text-[10.5px] text-ink-subtle">
            {presets.length} 个存档
          </span>
        {/if}
      </div>
      <p class="text-[12px] text-ink-subtle">
        {#if isSimple}
          像游戏存档一样保存「开哪几块屏、关哪几块屏、主屏是谁、每块屏的相对位置与刷新率」。切换时带 15 秒防黑屏自动还原保护。
        {:else}
          基于 Windows CCD（QueryDisplayConfig / SetDisplayConfig）按显示器硬件路径（EDID/UID）精准保存与恢复，跨双显卡、同型号多屏及重启后均不串号。
        {/if}
      </p>
    </div>

    <button
      type="button"
      onclick={() => (showSubsetBuilder ? (showSubsetBuilder = false) : openSubsetBuilder())}
      disabled={monitors.length === 0 || busy}
      class="inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-[12px] font-medium transition-colors cursor-pointer {showSubsetBuilder
        ? 'border-accent bg-accent-soft text-ink'
        : 'border-border bg-panel-alt text-ink hover:border-accent/50'}"
      title="不用先把屏幕关黑，直接勾选想保留的屏幕即可生成一个新存档"
    >
      <SlidersHorizontal size={13} />
      <span>{showSubsetBuilder ? '收起勾选器' : '勾选屏幕新建存档'}</span>
    </button>
  </div>

  <!-- Quick save current screen layout bar -->
  <div class="rounded-xl border border-border bg-panel-alt/80 p-3.5 space-y-2.5">
    <div class="flex flex-wrap items-center gap-2">
      <input
        bind:value={quickName}
        maxlength="48"
        placeholder={`给当前「开 ${activeCount} 屏${offCount > 0 ? ` / 关 ${offCount} 屏` : ''}」起个存档名…`}
        onkeydown={(e) => {
          if (e.key === 'Enter' && quickName.trim()) {
            e.preventDefault();
            void submitQuickSave();
          }
        }}
        class="min-w-[220px] flex-1 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12.5px] text-ink outline-none focus:border-accent"
      />
      <button
        type="button"
        onclick={() => void submitQuickSave()}
        disabled={!quickName.trim() || activeCount === 0 || busy}
        class="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1.5 text-[12.5px] font-semibold text-accent-ink hover:brightness-110 disabled:opacity-45 disabled:cursor-not-allowed cursor-pointer"
      >
        <BookmarkPlus size={14} /><span>保存当前屏幕为存档</span>
      </button>
    </div>
    <div class="flex flex-wrap items-center gap-1.5 text-[11px] text-ink-subtle">
      <span>常用命名：</span>
      {#each nameSuggestions as sug}
        <button
          type="button"
          onclick={() => (quickName = sug)}
          class="rounded-md border border-border bg-surface/80 px-2 py-0.5 text-ink-muted hover:border-accent/50 hover:text-ink cursor-pointer"
        >
          {sug}
        </button>
      {/each}
    </div>
  </div>

  <!-- Optional inline checklist builder: create gaming / dual-screen save slot WITHOUT turning off monitors first -->
  {#if showSubsetBuilder}
    <div class="rounded-xl border border-accent/45 bg-accent-soft/20 p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div class="text-[13px] font-semibold text-ink">
            勾选要保留开启的屏幕（不闪屏直接建存档）
          </div>
          <div class="text-[11.5px] text-ink-subtle">
            会自动完整保留已勾选屏幕当前的相对位置、分辨率、刷新率与旋转方向；未勾选的屏幕在切换到此存档时会被自动关闭。
          </div>
        </div>
        <div class="flex items-center gap-1.5 text-[11.5px]">
          <button
            type="button"
            onclick={keepOnlyPrimaryPresetDraft}
            class="rounded-md border border-border bg-panel px-2.5 py-1 text-ink hover:border-accent/60 cursor-pointer"
          >
            仅留主屏
          </button>
          <button
            type="button"
            onclick={selectAllSubset}
            class="rounded-md border border-border bg-panel px-2.5 py-1 text-ink hover:border-accent/60 cursor-pointer"
          >
            全选
          </button>
        </div>
      </div>

      <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {#each monitors as m (m.monitorKey)}
          {@const checked = !!subsetChecked[m.monitorKey]}
          {@const isPri = checked && subsetPrimary === m.monitorKey}
          <div
            class="flex items-center justify-between gap-2 rounded-lg border px-3 py-2 text-[12px] transition-colors {checked
              ? isPri
                ? 'border-purple-500/60 bg-purple-500/15'
                : 'border-accent/50 bg-panel'
              : 'border-dashed border-border bg-surface/50 opacity-70'}"
          >
            <label class="flex min-w-0 flex-1 items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                {checked}
                onchange={() => toggleSubsetKey(m.monitorKey)}
                class="h-3.5 w-3.5 accent-accent"
              />
              <span
                class="inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded px-1 font-mono text-[11px] font-bold {m.attached
                  ? m.isPrimary
                    ? 'bg-purple-600 text-white'
                    : 'bg-panel-alt text-ink border border-border'
                  : 'bg-border text-ink-subtle'}"
              >
                {m.attached ? m.displayNumber : '关'}
              </span>
              <span class="min-w-0">
                <span class="block truncate font-medium text-ink">{m.friendlyName}</span>
                <span class="block text-[10.5px] text-ink-subtle">
                  {m.width || m.preferredWidth}×{m.height || m.preferredHeight}
                  {#if m.refreshHz > 0} · {m.refreshHz}Hz{/if}
                  {#if !m.attached} · 当前已关{/if}
                </span>
              </span>
            </label>
            {#if checked}
              <button
                type="button"
                onclick={() => (subsetPrimary = m.monitorKey)}
                class="shrink-0 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium cursor-pointer {isPri
                  ? 'bg-purple-600 text-white'
                  : 'border border-border bg-surface text-ink-muted hover:text-ink'}"
              >
                {isPri ? '主屏' : '设主'}
              </button>
            {:else}
              <span class="shrink-0 text-[10.5px] text-ink-subtle">将关闭</span>
            {/if}
          </div>
        {/each}
      </div>

      <div class="flex flex-wrap items-center justify-between gap-2 pt-1">
        <span class="text-[11.5px] text-ink-muted">
          已选 <strong class="font-mono text-accent">{subsetSelectedKeys.length}</strong> 块开启 ·
          <strong class="font-mono text-ink">{monitors.length - subsetSelectedKeys.length}</strong> 块关闭
        </span>
        <div class="flex flex-wrap items-center gap-2">
          <input
            bind:value={subsetName}
            maxlength="48"
            placeholder="存档名称（如：打游戏双屏）"
            class="w-52 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink outline-none focus:border-accent"
          />
          <button
            type="button"
            onclick={() => (showSubsetBuilder = false)}
            class="rounded-lg border border-border bg-panel px-3 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
          >
            取消
          </button>
          <button
            type="button"
            onclick={() => void submitSubsetSave()}
            disabled={!subsetName.trim() || subsetSelectedKeys.length === 0 || busy}
            class="inline-flex items-center gap-1 rounded-lg bg-accent px-3.5 py-1.5 text-[12px] font-semibold text-accent-ink hover:brightness-110 disabled:opacity-45 cursor-pointer"
          >
            <Check size={13} /><span>生成此存档</span>
          </button>
        </div>
      </div>
    </div>
  {/if}

  <!-- Saved Preset Cards -->
  {#if presets.length === 0}
    <div class="rounded-xl border border-dashed border-border bg-surface/40 px-4 py-6 text-center space-y-1">
      <div class="text-[13px] font-medium text-ink-muted">还没有保存任何屏幕布局存档</div>
      <div class="text-[11.5px] text-ink-subtle">
        建议先输入「日常全屏办公」把你现在的 {activeCount} 屏完美位置存下来，再用右上角「勾选屏幕新建存档」建一个「打游戏 · 纯主屏」，之后随时一键来回切换！
      </div>
    </div>
  {:else}
    <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
      {#each presets as p (p.id)}
        {@const onEntries = p.monitors.filter((e) => e.enabled !== false)}
        {@const offEntries = p.monitors.filter((e) => e.enabled === false)}
        {@const activeNow = isPresetActiveNow(p)}
        {@const miniBoxes = buildMiniBoxes(p.monitors)}
        {@const isLegacy = !p.schemaVersion || p.schemaVersion < 2}
        <div
          class="flex flex-col justify-between gap-3 rounded-xl border p-3.5 transition-colors {activeNow
            ? 'border-emerald-500/55 bg-emerald-500/8'
            : 'border-border bg-panel-alt'}"
        >
          <div class="flex items-start gap-3">
            <!-- Proportional SVG mini-map showing active screens (filled) + disabled screens (dashed ghost) -->
            <div
              class="shrink-0 overflow-hidden rounded-lg border border-border-strong/70 bg-[#0d1118]"
              title={`开 ${onEntries.length} 屏${offEntries.length > 0 ? `，关 ${offEntries.length} 屏（虚线框）` : ''}`}
            >
              <svg viewBox="0 0 160 64" class="block h-[60px] w-[148px]">
                {#each miniBoxes as b (b.id)}
                  <rect
                    x={b.x}
                    y={b.y}
                    width={b.w}
                    height={b.h}
                    rx="2.5"
                    fill={b.enabled ? (b.isPrimary ? '#7e22ce' : '#334155') : 'transparent'}
                    stroke={b.enabled ? (b.isPrimary ? '#c084fc' : '#64748b') : '#475569'}
                    stroke-width={b.enabled ? 1 : 0.9}
                    stroke-dasharray={b.enabled ? undefined : '2.5 2'}
                    opacity={b.enabled ? 1 : 0.55}
                  />
                  {#if b.enabled && b.label && b.w >= 12 && b.h >= 12}
                    <text
                      x={b.x + b.w / 2}
                      y={b.y + b.h / 2 + 3.5}
                      text-anchor="middle"
                      fill="#ffffff"
                      font-size="9"
                      font-weight="700"
                    >{b.label}</text>
                  {/if}
                {/each}
              </svg>
            </div>

            <div class="min-w-0 flex-1 space-y-1">
              {#if editingId === p.id}
                <div class="flex items-center gap-1.5">
                  <input
                    bind:value={editingName}
                    maxlength="48"
                    onkeydown={(e) => {
                      if (e.key === 'Enter') void confirmRename(p);
                      if (e.key === 'Escape') editingId = null;
                    }}
                    class="min-w-0 flex-1 rounded-md border border-accent bg-surface px-2 py-0.5 text-[12.5px] font-semibold text-ink outline-none"
                  />
                  <button
                    type="button"
                    onclick={() => void confirmRename(p)}
                    class="rounded p-1 text-emerald-400 hover:bg-surface cursor-pointer"
                    title="保存名称"
                  >
                    <Check size={13} />
                  </button>
                  <button
                    type="button"
                    onclick={() => (editingId = null)}
                    class="rounded p-1 text-ink-subtle hover:bg-surface cursor-pointer"
                    title="取消"
                  >
                    <X size={13} />
                  </button>
                </div>
              {:else}
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="truncate text-[13.5px] font-semibold text-ink" title={p.name}>
                    {p.name}
                  </span>
                  {#if activeNow}
                    <span class="inline-flex items-center gap-0.5 rounded-full bg-emerald-500/20 px-2 py-0.5 text-[10px] font-semibold text-emerald-400">
                      <CheckCircle2 size={10} />当前
                    </span>
                  {/if}
                  {#if isLegacy}
                    <span
                      class="rounded-full bg-warn/15 px-1.5 py-0.5 text-[10px] text-warn"
                      title="旧版存档缺少硬件路径，建议切到该布局后点一次「覆盖更新」升级为精准 CCD 存档"
                    >
                      旧版
                    </span>
                  {/if}
                </div>
              {/if}

              <div class="text-[11.5px] text-ink-muted">
                开 <span class="font-mono font-semibold text-ink">{onEntries.length}</span> 屏
                {#if offEntries.length > 0}
                  · 关 <span class="font-mono text-ink-subtle">{offEntries.length}</span> 屏
                {/if}
                {#if formatSavedTime(p.updatedAt ?? p.createdAt)}
                  · <span class="text-ink-subtle">{formatSavedTime(p.updatedAt ?? p.createdAt)}</span>
                {/if}
              </div>

              <div class="truncate text-[11px] text-ink-subtle" title={p.description}>
                {onEntries
                  .map((e) => (e.isPrimary ? `★${e.edidName || e.friendlyName}` : e.edidName || e.friendlyName))
                  .join(' + ')}
              </div>
              {#if !isSimple}
                <div class="truncate font-mono text-[10px] text-ink-subtle">
                  {onEntries
                    .map((e) => `${e.width}×${e.height}@${e.refreshHz}Hz(${e.posX},${e.posY})`)
                    .join(' | ')}
                </div>
              {/if}
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2 border-t border-border/70 pt-2.5">
            <div class="flex items-center gap-1">
              <button
                type="button"
                onclick={() => void onOverwritePreset(p)}
                disabled={busy || activeCount === 0}
                class="inline-flex items-center gap-1 rounded-md border border-border bg-surface px-2 py-1 text-[11px] text-ink-muted hover:border-accent/50 hover:text-ink cursor-pointer"
                title="用你电脑当前的屏幕开关状态和位置覆盖这个存档"
              >
                <RefreshCw size={11} /><span>覆盖更新</span>
              </button>
              <button
                type="button"
                onclick={() => startRename(p)}
                disabled={busy}
                class="rounded-md border border-border bg-surface p-1 text-ink-muted hover:border-accent/50 hover:text-ink cursor-pointer"
                title="重命名存档"
              >
                <Pencil size={11.5} />
              </button>
              <button
                type="button"
                onclick={() => void onDeletePreset(p)}
                disabled={busy}
                class="rounded-md border border-border bg-surface p-1 text-ink-muted hover:border-danger/60 hover:text-danger cursor-pointer"
                title="删除存档"
              >
                <Trash2 size={11.5} />
              </button>
            </div>

            <button
              type="button"
              onclick={() => void onApplyPreset(p)}
              disabled={busy}
              class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1 text-[12px] font-semibold transition-all cursor-pointer {activeNow
                ? 'border border-emerald-500/40 bg-emerald-500/15 text-emerald-300 hover:bg-emerald-500/25'
                : 'bg-accent text-accent-ink hover:brightness-110'}"
            >
              <Play size={11.5} /><span>{activeNow ? '重新应用' : '一键切换'}</span>
            </button>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</section>
