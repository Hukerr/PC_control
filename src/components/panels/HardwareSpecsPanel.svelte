<script lang="ts">
  import { onMount } from 'svelte';
  import {
    Copy,
    Cpu,
    Download,
    HardDrive,
    Loader2,
    MemoryStick,
    Monitor,
    Network,
    RefreshCw,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { formatBytes } from '../../lib/format';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { HardwareSpecSheet } from '../../lib/types';

  let sheet = $state<HardwareSpecSheet | null>(null);
  let loading = $state(false);
  let exporting = $state(false);

  let isSimple = $derived(appStore.settings.uiMode === 'simple');

  onMount(() => {
    if (appStore.inTauri) void loadSpecs();
  });

  async function loadSpecs() {
    if (!appStore.inTauri) return;
    loading = true;
    try {
      sheet = await api.getHardwareSpecs();
    } catch (err) {
      appStore.pushToast('error', `读取硬件配置单失败：${formatApiError(err)}`);
    } finally {
      loading = false;
    }
  }

  async function copyFormat(fmt: 'txt' | 'md') {
    if (!sheet) return;
    try {
      await navigator.clipboard.writeText(fmt === 'md' ? sheet.markdownText : sheet.plainText);
      appStore.pushToast('ok', fmt === 'md' ? '已复制 Markdown 表格配置单' : '已复制纯文本配置单');
    } catch {
      appStore.pushToast('warn', '复制到剪贴板失败');
    }
  }

  async function exportFile(fmt: 'md' | 'txt') {
    if (!appStore.inTauri || exporting) return;
    try {
      const dir = await api.pickPathDialog({
        pickFolder: true,
        title: '选择保存硬件配置单的文件夹',
      });
      if (!dir) return;
      exporting = true;
      const saved = await api.exportHardwareSpecsFile(dir, fmt);
      appStore.pushToast('ok', `已导出配置单：${saved}`);
      await api.revealInExplorer(saved);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      exporting = false;
    }
  }
</script>

<div class="space-y-4">
  <section class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-panel p-5">
    <div class="space-y-1">
      <h3 class="text-[15px] font-semibold text-ink">
        {isSimple ? '本机完整硬件配置单' : '硬件配置单 · CIM / WMI + 64-bit 显存校正'}
      </h3>
      <p class="text-[12px] text-ink-subtle">
        如实读取 CPU、主板 BIOS、每根内存条、显卡与驱动、显示器、硬盘与网卡。升级配件、二手估价或发给别人排查故障时可一键复制导出。
      </p>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() => copyFormat('txt')}
        disabled={!sheet}
        class="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-white hover:brightness-110 disabled:opacity-50"
      >
        <Copy class="h-3.5 w-3.5" />
        <span>复制纯文本</span>
      </button>
      <button
        type="button"
        onclick={() => copyFormat('md')}
        disabled={!sheet}
        class="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 disabled:opacity-50"
      >
        <Copy class="h-3.5 w-3.5" />
        <span>复制 Markdown</span>
      </button>
      <button
        type="button"
        onclick={() => exportFile('md')}
        disabled={!sheet || exporting}
        class="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 disabled:opacity-50"
      >
        <Download class="h-3.5 w-3.5" />
        <span>导出 .md</span>
      </button>
      <button
        type="button"
        onclick={loadSpecs}
        disabled={loading}
        class="inline-flex items-center gap-1 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-[12px] text-ink-subtle hover:text-ink disabled:opacity-50"
      >
        {#if loading}<Loader2 class="h-3.5 w-3.5 animate-spin" />{:else}<RefreshCw class="h-3.5 w-3.5" />{/if}
      </button>
    </div>
  </section>

  {#if loading && !sheet}
    <div class="flex items-center justify-center gap-2 rounded-xl border border-border bg-panel py-14 text-[13px] text-ink-subtle">
      <Loader2 class="h-4 w-4 animate-spin text-accent" />
      <span>正在读取硬件规格信息…</span>
    </div>
  {:else if sheet}
    <div class="grid gap-3 md:grid-cols-2">
      <!-- CPU & OS -->
      <section class="rounded-xl border border-border bg-panel p-4 space-y-2.5">
        <div class="flex items-center gap-2 text-[13px] font-semibold text-ink">
          <Cpu class="h-4 w-4 text-accent" />
          <span>处理器与操作系统</span>
        </div>
        <div class="space-y-1.5 text-[12.5px]">
          <div class="flex justify-between gap-2">
            <span class="text-ink-subtle">处理器</span>
            <span class="text-right font-medium text-ink">{sheet.cpuName}</span>
          </div>
          <div class="flex justify-between gap-2">
            <span class="text-ink-subtle">核心 / 线程</span>
            <span class="font-mono text-ink">{sheet.cpuCores} 核 / {sheet.cpuThreads} 线程{#if !isSimple && sheet.cpuMaxMhz} · {sheet.cpuMaxMhz} MHz{/if}</span>
          </div>
          <div class="flex justify-between gap-2">
            <span class="text-ink-subtle">操作系统</span>
            <span class="text-right text-ink">{sheet.osName} {sheet.osVersion}</span>
          </div>
          {#if !isSimple}
            <div class="flex justify-between gap-2">
              <span class="text-ink-subtle">内部版本 / 安装日</span>
              <span class="font-mono text-[11.5px] text-ink-subtle">Build {sheet.osBuild} ({sheet.osArch}) · {sheet.installDate || '-'}</span>
            </div>
          {/if}
          <div class="flex justify-between gap-2 border-t border-border/60 pt-1.5">
            <span class="text-ink-subtle">主板</span>
            <span class="text-right font-medium text-ink">{sheet.boardVendor} {sheet.boardProduct}</span>
          </div>
          <div class="flex justify-between gap-2">
            <span class="text-ink-subtle">BIOS 版本</span>
            <span class="font-mono text-[11.5px] text-ink">{sheet.biosVersion || '-'}{#if sheet.biosDate} ({sheet.biosDate}){/if}</span>
          </div>
        </div>
      </section>

      <!-- RAM -->
      <section class="rounded-xl border border-border bg-panel p-4 space-y-2.5">
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-2 text-[13px] font-semibold text-ink">
            <MemoryStick class="h-4 w-4 text-accent" />
            <span>内存条详情</span>
          </div>
          <span class="rounded-full bg-accent-soft px-2 py-0.5 font-mono text-[11px] font-semibold text-accent">
            总计 {formatBytes(sheet.totalRamBytes)}
          </span>
        </div>
        {#if sheet.ramModules.length === 0}
          <p class="text-[12px] text-ink-subtle">未读取到单条 SPD 信息（总物理内存 {formatBytes(sheet.totalRamBytes)}）。</p>
        {:else}
          <div class="space-y-1.5">
            {#each sheet.ramModules as m, idx (`${m.slot}-${idx}`)}
              <div class="rounded-lg border border-border bg-surface/60 px-3 py-2 text-[12px]">
                <div class="flex items-center justify-between font-medium text-ink">
                  <span>{formatBytes(m.capacityBytes)} {m.memoryType} · {m.manufacturer}</span>
                  <span class="font-mono text-accent">{m.speedMhz} MHz</span>
                </div>
                {#if !isSimple}
                  <div class="mt-0.5 font-mono text-[10.5px] text-ink-subtle">
                    插槽 {m.slot}{#if m.partNumber} · 型号 {m.partNumber}{/if}
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </section>

      <!-- GPU & Monitors -->
      <section class="rounded-xl border border-border bg-panel p-4 space-y-2.5">
        <div class="flex items-center gap-2 text-[13px] font-semibold text-ink">
          <Monitor class="h-4 w-4 text-accent" />
          <span>显卡与显示器</span>
        </div>
        <div class="space-y-1.5">
          {#each sheet.gpus as g, idx (`${g.name}-${idx}`)}
            <div class="rounded-lg border border-border bg-surface/60 px-3 py-2 text-[12px]">
              <div class="flex items-center justify-between gap-2">
                <span class="font-medium text-ink">
                  {g.name}
                  {#if g.isVirtual}
                    <span class="ml-1 rounded bg-surface px-1.5 py-0.5 text-[10px] text-ink-subtle ring-1 ring-border">虚拟屏</span>
                  {/if}
                </span>
                <span class="shrink-0 font-mono text-[11px] text-accent">{g.vramText}</span>
              </div>
              <div class="mt-0.5 text-[11px] text-ink-subtle">
                驱动 {g.driverVersion || '-'}{#if g.driverDate} ({g.driverDate}){/if}{#if g.resolution} · {g.resolution}{/if}
              </div>
            </div>
          {/each}
          {#if sheet.monitors.length > 0}
            <div class="pt-1 text-[11.5px] font-medium text-ink-subtle">已连接物理显示器</div>
            {#each sheet.monitors as mon, idx (`${mon.model}-${idx}`)}
              <div class="flex items-center justify-between rounded-lg border border-border/70 bg-surface/40 px-3 py-1.5 text-[12px]">
                <span class="text-ink">{mon.manufacturer} {mon.model}</span>
                {#if mon.year}<span class="font-mono text-[11px] text-ink-subtle">{mon.year} 年</span>{/if}
              </div>
            {/each}
          {/if}
        </div>
      </section>

      <!-- Disks & NICs -->
      <section class="rounded-xl border border-border bg-panel p-4 space-y-2.5">
        <div class="flex items-center gap-2 text-[13px] font-semibold text-ink">
          <HardDrive class="h-4 w-4 text-accent" />
          <span>物理硬盘与网卡</span>
        </div>
        <div class="space-y-1.5">
          {#each sheet.disks as d, idx (`${d.model}-${idx}`)}
            <div class="flex items-center justify-between rounded-lg border border-border bg-surface/60 px-3 py-2 text-[12px]">
              <div class="min-w-0">
                <div class="truncate font-medium text-ink">{d.model}</div>
                <div class="text-[11px] text-ink-subtle">
                  {d.mediaType || '硬盘'} · {d.interfaceType}{#if !isSimple && d.firmware} · 固件 {d.firmware}{/if}
                </div>
              </div>
              <span class="ml-2 shrink-0 font-mono font-semibold text-ink">{formatBytes(d.sizeBytes)}</span>
            </div>
          {/each}

          {#if sheet.nics.length > 0}
            <div class="flex items-center gap-1.5 pt-1 text-[11.5px] font-medium text-ink-subtle">
              <Network class="h-3.5 w-3.5" />
              <span>物理网卡</span>
            </div>
            {#each sheet.nics as n, idx (`${n.name}-${idx}`)}
              <div class="rounded-lg border border-border/70 bg-surface/40 px-3 py-1.5 text-[11.5px]">
                <div class="flex items-center justify-between gap-2">
                  <span class="font-medium text-ink">{n.name} · {n.description}</span>
                  <span class="shrink-0 font-mono text-ink-subtle">{n.speedLabel || n.status}</span>
                </div>
                {#if !isSimple && n.macAddress}
                  <div class="font-mono text-[10.5px] text-ink-subtle">MAC: {n.macAddress}</div>
                {/if}
              </div>
            {/each}
          {/if}
        </div>
      </section>
    </div>

    {#if !isSimple}
      <section class="rounded-xl border border-border bg-panel p-4">
        <div class="mb-2 text-[12px] font-medium text-ink-subtle">纯文本预览（生成于 {sheet.generatedAt}）</div>
        <pre class="max-h-60 overflow-auto rounded-lg border border-border bg-surface p-3 font-mono text-[11px] leading-relaxed text-ink">{sheet.plainText}</pre>
      </section>
    {/if}
  {/if}
</div>
