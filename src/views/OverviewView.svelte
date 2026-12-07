<script lang="ts">
  import { onMount } from 'svelte';
  import {
    ArrowLeft,
    ArrowRight,
    Briefcase,
    ChevronRight,
    Coffee,
    Cpu,
    Database,
    ExternalLink,
    Gamepad2,
    Gauge,
    HardDrive,
    History,
    Leaf,
    MemoryStick,
    Minimize2,
    Monitor,
    Moon,
    Play,
    Plus,
    RefreshCw,
    Rocket,
    ShieldCheck,
    Sparkles,
    Star,
    Trash2,
    Wifi,
    X,
  } from 'lucide-svelte';
  import ModeToggle from '../components/ModeToggle.svelte';
  import ModuleIcon from '../components/ModuleIcon.svelte';
  import HealthCheckPanel from '../components/panels/HealthCheckPanel.svelte';
  import { api, formatApiError } from '../lib/api';
  import { MODULES } from '../lib/catalog';
  import { formatBytes, formatCountdown, formatUptime } from '../lib/format';
  import { appStore } from '../lib/stores/app.svelte';
  import type { DashboardExtra, KeepAwakeMode, NativeToolId, SceneProfile } from '../lib/types';

  let extra = $state<DashboardExtra | null>(null);
  let loadingExtra = $state(false);
  let healthOpen = $state(false);
  let createOpen = $state(false);

  $effect(() => {
    void appStore.tabRequestNonce;
    const req = appStore.consumeTabFor('overview');
    if (req === 'health') healthOpen = true;
    else if (req === 'home') healthOpen = false;
  });
  let newName = $state('');
  let newDesc = $state('');
  let newPowerPlan = $state<string>('balanced');
  let newKeepAwake = $state<string>('off');
  let newVideoMins = $state<string>('10');
  let newSleepMins = $state<string>('30');
  let newWinTheme = $state<string>('');

  let isSimple = $derived(appStore.settings.uiMode === 'simple');
  let ov = $derived(appStore.overview);
  let allModules = $derived(MODULES.filter((m) => m.id !== 'overview' && m.id !== 'settings'));

  const awakeOptions: { id: KeepAwakeMode; simpleLabel: string; label: string; desc: string }[] = [
    { id: 'off', simpleLabel: '正常（关闭）', label: '关闭', desc: '按系统设好的时间自动息屏和睡眠' },
    { id: 'system_only', simpleLabel: '不睡眠，允许息屏', label: '保持唤醒（可熄屏）', desc: '屏幕照常黑屏省电，适合远程连接或挂机下载' },
    { id: 'system_and_display', simpleLabel: '屏幕一直亮着', label: '系统与屏幕常亮', desc: '电脑不睡眠，显示器也不自动黑屏' },
  ];

  const quickTools: { id: NativeToolId; label: string; desc: string; cmd: string }[] = [
    { id: 'power_options', label: '电源选项', desc: '旧版控制面板电源', cmd: 'powercfg.cpl' },
    { id: 'task_scheduler', label: '任务计划', desc: '系统定时任务', cmd: 'taskschd.msc' },
    { id: 'services', label: '服务管理', desc: 'Windows 后台服务', cmd: 'services.msc' },
    { id: 'device_manager', label: '设备管理', desc: '驱动与硬件状态', cmd: 'devmgmt.msc' },
    { id: 'network_adapters', label: '网络连接', desc: '有线/无线网卡列表', cmd: 'ncpa.cpl' },
    { id: 'environment_variables', label: '环境变量', desc: 'PATH 与系统变量', cmd: 'sysdm.cpl' },
    { id: 'group_policy', label: '组策略', desc: '高级系统策略', cmd: 'gpedit.msc' },
    { id: 'registry_editor', label: '注册表', desc: '底层系统配置', cmd: 'regedit.exe' },
  ];

  async function refreshAll() {
    if (!appStore.inTauri) return;
    loadingExtra = true;
    try {
      const [_, ex] = await Promise.all([appStore.refreshOverview(), api.getDashboardExtra()]);
      extra = ex;
    } catch (err) {
      appStore.pushToast('warn', `读取实时状态失败：${formatApiError(err)}`);
    } finally {
      loadingExtra = false;
    }
  }

  async function applyScene(p: SceneProfile) {
    appStore.busyLabel = `正在切换至「${p.name}」场景…`;
    try {
      const res = await api.executeAction('profile.apply', { id: p.id });
      await Promise.all([refreshAll(), appStore.refreshElevation()]);
      appStore.pushToast('ok', `${res.message}（可一键撤销）`);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function saveCustomScene() {
    if (!newName.trim()) {
      appStore.pushToast('warn', '请填写场景名称');
      return;
    }
    appStore.busyLabel = `正在保存场景「${newName.trim()}」…`;
    try {
      const res = await api.executeAction('profile.save', {
        name: newName.trim(),
        description: newDesc.trim() || '自定义一键快捷场景组合',
        powerPlan: newPowerPlan || null,
        keepAwake: newKeepAwake || null,
        videoIdleSecs: newVideoMins === '' ? null : Math.max(0, Number(newVideoMins) || 0) * 60,
        standbyIdleSecs: newSleepMins === '' ? null : Math.max(0, Number(newSleepMins) || 0) * 60,
        windowsTheme: newWinTheme || null,
      });
      createOpen = false;
      newName = '';
      newDesc = '';
      await refreshAll();
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function deleteCustomScene(p: SceneProfile) {
    appStore.busyLabel = `正在删除场景「${p.name}」…`;
    try {
      const res = await api.executeAction('profile.delete', { id: p.id });
      await refreshAll();
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  function planHintLabel(p: string | null): string {
    if (p === 'balanced') return '平衡电源';
    if (p === 'high') return '高性能电源';
    if (p === 'saver') return '节能电源';
    return p ? '自定义电源' : '';
  }

  onMount(() => {
    void refreshAll();
  });
</script>

<div class="mx-auto {isSimple ? 'max-w-5xl space-y-4' : 'max-w-6xl space-y-5'}">
  <!-- Host & Mode Banner -->
  <section class="rounded-xl border border-border bg-panel p-5">
    <div class="flex flex-wrap items-start justify-between gap-4">
      <div class="space-y-1">
        {#if isSimple}
          <div class="flex items-center gap-2">
            <span class="inline-flex h-2 w-2 rounded-full bg-ok"></span>
            <span class="text-[12px] text-ink-subtle">
              {ov ? `你的电脑「${ov.computerName}」运行正常 · 已开机 ${formatUptime(ov.uptimeSecs)}` : '正在连接本地引擎…'}
            </span>
          </div>
          <h2 class="text-[17px] font-semibold tracking-tight text-ink">
            欢迎回来，所有电脑常用开关都在这里
          </h2>
          <p class="text-[12.5px] text-ink-subtle">
            默认开启<strong>「简单模式」</strong>，每项设置都有大白话说明，改错了可以去「审计与快照回滚」一键撤销。
          </p>
        {:else}
          <div class="flex items-center gap-2">
            <span class="inline-flex h-2 w-2 rounded-full bg-ok"></span>
            <span class="text-[11.5px] font-medium text-ink-subtle">
              {ov ? `${ov.computerName} · ${ov.osProductName} ${ov.osDisplayVersion} (Build ${ov.osBuild})` : '等待连接本地 Rust 引擎…'}
            </span>
          </div>
          <h2 class="text-[18px] font-semibold tracking-tight text-ink">
            {ov ? `${ov.boardVendor} ${ov.boardProduct}` : 'PC Control 本地系统控制中心'}
          </h2>
          <p class="flex items-center gap-1.5 text-[12.5px] text-ink-muted">
            <Cpu size={14} class="text-ink-subtle shrink-0" />
            <span>{ov ? ov.cpuName : 'Tauri v2 (Rust) + Svelte 5 + SQLite'}</span>
          </p>
        {/if}
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <ModeToggle />
        <button
          type="button"
          onclick={() => (healthOpen = !healthOpen)}
          disabled={!appStore.inTauri}
          class="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12px] font-medium transition cursor-pointer disabled:opacity-50 {healthOpen
            ? 'border-accent bg-accent-soft text-accent'
            : 'border-border bg-panel-alt text-ink hover:border-accent/50 hover:text-accent'}"
        >
          <Sparkles size={13.5} />
          <span>{healthOpen ? '收起体检' : '一键体检'}</span>
        </button>
        <button
          type="button"
          onclick={() => appStore.navigate('network', 'speed', '一键宽带测速')}
          class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 hover:text-accent cursor-pointer"
        >
          <Gauge size={13.5} class="text-accent" />
          <span>一键测速</span>
        </button>
        <button
          type="button"
          onclick={() => void refreshAll()}
          disabled={loadingExtra || !appStore.inTauri}
          title="手动刷新一次硬件状态（平时零后台轮询）"
          class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 text-[12px] font-medium text-ink-muted hover:text-ink disabled:opacity-50 cursor-pointer"
        >
          <RefreshCw size={13.5} class={loadingExtra ? 'animate-spin' : ''} />
          <span>刷新</span>
        </button>
        {#if !isSimple}
          <button
            type="button"
            onclick={() => void appStore.pingElevation()}
            disabled={!appStore.inTauri || !!appStore.busyLabel}
            class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 hover:bg-accent-soft disabled:opacity-50 cursor-pointer"
          >
            <ShieldCheck size={14} class="text-accent" />
            <span>验证 UAC</span>
          </button>
        {/if}
        <button
          type="button"
          onclick={() => void appStore.minimizeToTrayOnly()}
          disabled={!appStore.inTauri}
          title="关闭窗口仅保留右下角托盘图标，极致省内存"
          class="flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-accent-ink hover:opacity-90 disabled:opacity-50 cursor-pointer"
        >
          <Minimize2 size={13.5} />
          <span>{isSimple ? '收进右下角托盘' : '释放窗口转纯托盘'}</span>
        </button>
      </div>
    </div>

    {#if ov && !isSimple}
      <div class="mt-4 flex flex-wrap gap-2 border-t border-border pt-3.5 text-[11.5px]">
        <span class="rounded-md bg-surface px-2.5 py-1 text-ink-muted ring-1 ring-border">
          形态：{ov.power.hasBattery ? '笔记本（含电池）' : '台式机（无电池）'}
        </span>
        <span class="rounded-md bg-surface px-2.5 py-1 ring-1 ring-border {ov.power.supportsS3 ? 'text-ok' : 'text-ink-subtle'}">
          S3 待机：{ov.power.supportsS3 ? '支持' : '不支持'}
        </span>
        <span class="rounded-md bg-surface px-2.5 py-1 ring-1 ring-border {ov.power.supportsHibernate ? 'text-ok' : 'text-ink-subtle'}">
          休眠 (S4)：{ov.power.supportsHibernate ? (ov.power.hiberFilePresent ? '已启用' : '支持/未启用') : '不支持'}
        </span>
        <span class="rounded-md bg-surface px-2.5 py-1 ring-1 ring-border text-ink-muted">
          快速启动：{ov.power.fastStartupEnabled === null ? '未知' : ov.power.fastStartupEnabled ? '已开启' : '已关闭'}
        </span>
        <span class="rounded-md bg-surface px-2.5 py-1 ring-1 ring-border text-ink-muted">
          远程桌面 RDP：{ov.power.rdpEnabled === null ? '未知' : ov.power.rdpEnabled ? '已开启' : '已关闭'}
        </span>
        {#if extra && extra.telemetry.gpuNames.length > 0}
          <span class="rounded-md bg-surface px-2.5 py-1 ring-1 ring-border text-ink-subtle">
            显卡：{extra.telemetry.gpuNames.join(' / ')}
          </span>
        {/if}
      </div>
    {/if}
  </section>

  {#if healthOpen}
    <HealthCheckPanel />
  {/if}

  <!-- Favorites, Recent & Portable External Tools -->
  {#if appStore.favorites.length > 0 || appStore.history.length > 0 || appStore.externalTools.length > 0}
    <section class="rounded-xl border border-border bg-panel p-4 space-y-3.5">
      {#if appStore.favorites.length > 0}
        <div class="space-y-2">
          <div class="flex items-center justify-between">
            <h3 class="flex items-center gap-1.5 text-[13.5px] font-semibold text-ink">
              <Star size={14} class="text-warn" fill="currentColor" />
              <span>我的常用收藏</span>
            </h3>
            <span class="text-[11px] text-ink-subtle">在任意页面顶部点星标即可置顶到这里，支持左右调整顺序</span>
          </div>
          <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {#each appStore.favorites as fav, idx (fav.id)}
              <div class="group flex items-center justify-between gap-2 rounded-lg border border-border bg-surface/60 px-3 py-2 hover:border-accent/60">
                <button
                  type="button"
                  onclick={() => appStore.navigate(fav.route, fav.tab, fav.label)}
                  class="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer"
                >
                  <ModuleIcon route={fav.route} size={14} class="shrink-0 text-accent" />
                  <div class="min-w-0">
                    <div class="truncate text-[12.5px] font-medium text-ink group-hover:text-accent">{fav.label}</div>
                    <div class="truncate text-[10.5px] text-ink-subtle">{fav.desc}</div>
                  </div>
                </button>
                <div class="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100">
                  <button
                    type="button"
                    onclick={() => void appStore.moveFavorite(idx, -1)}
                    disabled={idx === 0}
                    class="rounded p-0.5 text-ink-subtle hover:text-ink disabled:opacity-25 cursor-pointer"
                    title="左移"
                  >
                    <ArrowLeft size={11} />
                  </button>
                  <button
                    type="button"
                    onclick={() => void appStore.moveFavorite(idx, 1)}
                    disabled={idx === appStore.favorites.length - 1}
                    class="rounded p-0.5 text-ink-subtle hover:text-ink disabled:opacity-25 cursor-pointer"
                    title="右移"
                  >
                    <ArrowRight size={11} />
                  </button>
                  <button
                    type="button"
                    onclick={() => void appStore.toggleFavorite(fav)}
                    class="rounded p-0.5 text-ink-subtle hover:text-danger cursor-pointer"
                    title="取消收藏"
                  >
                    <X size={11} />
                  </button>
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/if}

      <div class="flex flex-wrap items-center justify-between gap-3 {appStore.favorites.length > 0 ? 'border-t border-border/70 pt-2.5' : ''}">
        {#if appStore.history.length > 0}
          <div class="flex flex-wrap items-center gap-1.5 text-[11.5px]">
            <span class="text-ink-subtle">最近访问：</span>
            {#each appStore.history.slice(0, 6) as h (`${h.route}:${h.tab ?? ''}`)}
              <button
                type="button"
                onclick={() => appStore.navigate(h.route, h.tab, h.label)}
                class="rounded-full border border-border bg-surface px-2.5 py-0.5 text-ink-muted hover:border-accent hover:text-accent cursor-pointer"
              >
                {h.label}
              </button>
            {/each}
          </div>
        {/if}

        {#if appStore.externalTools.length > 0}
          <div class="flex flex-wrap items-center gap-1.5 text-[11.5px]">
            <span class="text-ink-subtle">外部工具：</span>
            {#each appStore.externalTools.slice(0, 4) as t (t.id)}
              <button
                type="button"
                onclick={() => void appStore.launchExternalTool(t.id)}
                disabled={!t.exists}
                class="inline-flex items-center gap-1 rounded-full border border-accent/30 bg-accent-soft px-2.5 py-0.5 text-accent hover:bg-accent hover:text-white disabled:opacity-40 cursor-pointer"
              >
                <Play size={10} /> {t.name}
              </button>
            {/each}
            <button
              type="button"
              onclick={() => appStore.navigate('toolbox', 'external', '我的便携工具')}
              class="text-ink-subtle hover:text-accent hover:underline cursor-pointer"
            >
              管理全部 →
            </button>
          </div>
        {/if}
      </div>
    </section>
  {/if}

  <!-- Live Telemetry Cards (Manual refresh, zero idle polling) -->
  <section class="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
    <div class="rounded-xl border border-border bg-panel p-4">
      <div class="flex items-center justify-between text-[12px] text-ink-subtle">
        <span>{isSimple ? '处理器 (CPU) 忙碌度' : 'CPU 瞬时负载'}</span>
        <Cpu size={15} />
      </div>
      <div class="mt-2 flex items-baseline gap-2">
        <span class="font-mono text-[22px] font-semibold tabular-nums text-ink">
          {extra ? `${extra.telemetry.cpuUsagePercent}%` : '—'}
        </span>
        <span class="text-[11.5px] text-ink-subtle">
          {extra ? `${extra.telemetry.logicalCores} 线程 · ${extra.telemetry.activePowerPlan}` : '采样中…'}
        </span>
      </div>
      <div class="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-surface">
        <div
          class="h-full rounded-full transition-all duration-300 {(extra?.telemetry.cpuUsagePercent ?? 0) > 80 ? 'bg-danger' : 'bg-accent'}"
          style="width: {extra ? extra.telemetry.cpuUsagePercent : 0}%"
        ></div>
      </div>
    </div>

    <div class="rounded-xl border border-border bg-panel p-4">
      <div class="flex items-center justify-between text-[12px] text-ink-subtle">
        <span>内存使用情况</span>
        <MemoryStick size={15} />
      </div>
      <div class="mt-2 flex items-baseline gap-2">
        <span class="font-mono text-[22px] font-semibold tabular-nums text-ink">
          {ov ? `${ov.memoryLoadPercent}%` : '—'}
        </span>
        <span class="text-[11.5px] text-ink-subtle font-mono tabular-nums">
          {ov ? `${formatBytes(ov.memoryUsedBytes)} / ${formatBytes(ov.memoryTotalBytes)}` : ''}
        </span>
      </div>
      <div class="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-surface">
        <div
          class="h-full rounded-full transition-all duration-300 {(ov?.memoryLoadPercent ?? 0) > 85 ? 'bg-warn' : 'bg-accent'}"
          style="width: {ov ? ov.memoryLoadPercent : 0}%"
        ></div>
      </div>
    </div>

    <button
      type="button"
      onclick={() => appStore.navigate('network')}
      class="rounded-xl border border-border bg-panel p-4 text-left transition-colors hover:border-border-strong cursor-pointer"
    >
      <div class="flex items-center justify-between text-[12px] text-ink-subtle">
        <span>{isSimple ? '当前网络连接' : '活跃网络链路'}</span>
        <Wifi size={15} />
      </div>
      <div class="mt-2 truncate text-[16px] font-semibold text-ink">
        {extra ? extra.telemetry.activeNetLabel : '检测中…'}
      </div>
      <div class="mt-1.5 truncate text-[11.5px] text-ink-subtle {isSimple ? '' : 'font-mono'}">
        {#if extra}
          {isSimple
            ? extra.telemetry.activeNetSpeed || '点击管理网络与 DNS'
            : `${extra.telemetry.activeNetIpv4} · ${extra.telemetry.activeNetSpeed}`}
        {:else}
          —
        {/if}
      </div>
    </button>

    {#if isSimple}
      <button
        type="button"
        onclick={() => appStore.navigate('system')}
        class="rounded-xl border border-border bg-panel p-4 text-left transition-colors hover:border-border-strong cursor-pointer"
      >
        <div class="flex items-center justify-between text-[12px] text-ink-subtle">
          <span>硬盘剩余空间</span>
          <HardDrive size={15} />
        </div>
        {#if extra && extra.telemetry.disks.length > 0}
          {@const cDisk = extra.telemetry.disks[0]}
          <div class="mt-2 flex items-baseline gap-2">
            <span class="font-mono text-[20px] font-semibold tabular-nums text-ink">
              {formatBytes(cDisk.freeBytes)}
            </span>
            <span class="text-[11.5px] text-ink-subtle">{cDisk.drive} 盘可用</span>
          </div>
          <div class="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-surface">
            <div
              class="h-full rounded-full transition-all {cDisk.usedPercent > 88 ? 'bg-danger' : 'bg-ok'}"
              style="width: {cDisk.usedPercent}%"
            ></div>
          </div>
        {:else}
          <div class="mt-2 text-[14px] text-ink-subtle">读取中…</div>
        {/if}
      </button>
    {:else}
      <button
        type="button"
        onclick={() => appStore.navigate('audit')}
        class="rounded-xl border border-border bg-panel p-4 text-left transition-colors hover:border-border-strong cursor-pointer"
      >
        <div class="flex items-center justify-between text-[12px] text-ink-subtle">
          <span>审计日志 / 快照</span>
          <Database size={15} />
        </div>
        <div class="mt-2 font-mono text-[22px] font-semibold tabular-nums text-ink">
          {ov ? `${ov.auditCount} / ${ov.snapshotCount}` : '—'}
        </div>
        <div class="mt-1.5 text-[11.5px] text-ink-subtle">
          {appStore.elevation.active
            ? appStore.elevation.isSelfElevated
              ? '管理员模式运行中'
              : `授权窗剩余 ${formatCountdown(appStore.elevation.remainingSecs)}`
            : `宿主 ${ov ? formatBytes(ov.appWorkingSetBytes) : '—'} · DB ${ov ? formatBytes(ov.dbSizeBytes) : '—'}`}
        </div>
      </button>
    {/if}
  </section>

  <!-- Disk bars (if multiple fixed drives or in expert mode) -->
  {#if extra && extra.telemetry.disks.length > (isSimple ? 1 : 0)}
    <section class="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
      {#each extra.telemetry.disks as d (d.drive)}
        <div class="rounded-xl border border-border bg-panel px-4 py-3 space-y-1.5">
          <div class="flex items-center justify-between text-[12px]">
            <span class="font-semibold text-ink">{d.drive} 盘</span>
            <span class="font-mono text-[11px] text-ink-subtle">
              可用 {formatBytes(d.freeBytes)} / 共 {formatBytes(d.totalBytes)} ({d.usedPercent}%)
            </span>
          </div>
          <div class="h-1.5 w-full overflow-hidden rounded-full bg-surface">
            <div
              class="h-full rounded-full {d.usedPercent > 90 ? 'bg-danger' : d.usedPercent > 75 ? 'bg-warn' : 'bg-accent'}"
              style="width: {d.usedPercent}%"
            ></div>
          </div>
        </div>
      {/each}
    </section>
  {/if}

  <!-- One-Click Scene Profiles -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-3.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="space-y-0.5">
        <div class="flex items-center gap-2">
          <Sparkles size={16} class="text-accent" />
          <h3 class="text-[14.5px] font-semibold text-ink">一键场景方案</h3>
        </div>
        <p class="text-[12px] text-ink-subtle">
          根据当前要做的事点一下，自动联动调整电源模式、防休眠与息屏时间（托盘右键也能随时切换，支持撤销）。
        </p>
      </div>
      <button
        type="button"
        onclick={() => (createOpen = true)}
        disabled={!appStore.inTauri}
        class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 hover:text-accent cursor-pointer"
      >
        <Plus size={13.5} />
        <span>新建我的场景</span>
      </button>
    </div>

    {#if extra}
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {#each extra.profiles as p (p.id)}
          {@const active = extra.lastAppliedProfileId === p.id}
          <div
            class="flex flex-col justify-between rounded-xl border p-4 transition-all {active
              ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
              : 'border-border bg-panel-alt hover:border-border-strong'}"
          >
            <div class="space-y-2">
              <div class="flex items-center justify-between gap-2">
                <div class="flex min-w-0 items-center gap-2">
                  <span
                    class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border {active
                      ? 'border-accent/30 bg-accent/15 text-accent'
                      : 'border-border bg-panel text-ink-muted'}"
                  >
                    {#if p.icon === 'briefcase'}
                      <Briefcase size={15} />
                    {:else if p.icon === 'gamepad'}
                      <Gamepad2 size={15} />
                    {:else if p.icon === 'monitor'}
                      <Monitor size={15} />
                    {:else if p.icon === 'moon'}
                      <Moon size={15} />
                    {:else if p.icon === 'leaf'}
                      <Leaf size={15} />
                    {:else}
                      <Sparkles size={15} />
                    {/if}
                  </span>
                  <span class="truncate text-[14px] font-semibold text-ink">{p.name}</span>
                </div>
                <span class="shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-medium {active ? 'bg-accent text-accent-ink' : 'bg-surface text-ink-muted ring-1 ring-border'}">
                  {active ? '上次启用' : p.badge}
                </span>
              </div>
              <p class="text-[12px] leading-relaxed text-ink-muted">{p.description}</p>
              {#if !isSimple}
                <div class="flex flex-wrap gap-1 pt-0.5 text-[10.5px] font-mono text-ink-subtle">
                  {#if p.powerPlan}
                    <span class="rounded bg-panel px-1.5 py-0.5 ring-1 ring-border">{planHintLabel(p.powerPlan)}</span>
                  {/if}
                  {#if p.keepAwake}
                    <span class="rounded bg-panel px-1.5 py-0.5 ring-1 ring-border">awake={p.keepAwake}</span>
                  {/if}
                  {#if p.videoIdleSecs !== null}
                    <span class="rounded bg-panel px-1.5 py-0.5 ring-1 ring-border">息屏 {p.videoIdleSecs / 60}m</span>
                  {/if}
                  {#if p.standbyIdleSecs !== null}
                    <span class="rounded bg-panel px-1.5 py-0.5 ring-1 ring-border">睡眠 {p.standbyIdleSecs / 60}m</span>
                  {/if}
                </div>
              {/if}
            </div>

            <div class="mt-3 flex items-center justify-between gap-2 pt-2 border-t border-border/60">
              <button
                type="button"
                onclick={() => void applyScene(p)}
                disabled={!!appStore.busyLabel}
                class="flex-1 rounded-lg px-3 py-1.5 text-[12px] font-medium transition-colors cursor-pointer disabled:opacity-50 {active
                  ? 'bg-accent text-accent-ink hover:opacity-90'
                  : 'border border-border bg-panel text-ink hover:border-accent hover:text-accent'}"
              >
                {active ? '再次应用' : '一键切换'}
              </button>
              {#if !p.builtin}
                <button
                  type="button"
                  onclick={() => void deleteCustomScene(p)}
                  title="删除自定义场景"
                  class="rounded-lg border border-border bg-panel p-1.5 text-ink-subtle hover:border-danger/50 hover:text-danger cursor-pointer"
                >
                  <Trash2 size={13.5} />
                </button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {:else}
      <div class="py-6 text-center text-[12.5px] text-ink-subtle">正在加载场景方案…</div>
    {/if}
  </section>

  <!-- Quick Keep-Awake (Caffeine) -->
  <section class="rounded-xl border border-border bg-panel p-5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <Coffee size={16} class="text-accent" />
        <h3 class="text-[14px] font-semibold text-ink">
          {isSimple ? '临时不让电脑睡' : '临时防休眠（咖啡因模式）'}
        </h3>
      </div>
      <span class="text-[11.5px] text-ink-subtle">
        {#if isSimple}
          临时挂机或看视频用，退出软件后自动恢复
        {:else}
          调用 Win32 <code class="font-mono text-ink-muted">SetThreadExecutionState</code>，与托盘菜单实时同步
        {/if}
      </span>
    </div>
    <div class="mt-3 grid grid-cols-1 gap-2.5 md:grid-cols-3">
      {#each awakeOptions as opt}
        {@const active = (ov?.keepAwakeMode ?? 'off') === opt.id}
        <button
          type="button"
          onclick={() => void appStore.setKeepAwake(opt.id)}
          disabled={!appStore.inTauri || !!appStore.busyLabel}
          class="flex flex-col items-start rounded-lg border px-3.5 py-3 text-left transition-all cursor-pointer disabled:opacity-50 {active
            ? 'border-accent bg-accent-soft ring-1 ring-accent/30'
            : 'border-border bg-panel-alt hover:border-border-strong'}"
        >
          <div class="flex w-full items-center justify-between">
            <span class="text-[13px] font-semibold text-ink">{isSimple ? opt.simpleLabel : opt.label}</span>
            {#if active}
              <span class="rounded-full bg-accent px-2 py-0.5 text-[10px] font-semibold text-accent-ink">当前</span>
            {/if}
          </div>
          <span class="mt-1 text-[11.5px] text-ink-subtle">{opt.desc}</span>
        </button>
      {/each}
    </div>
  </section>

  <!-- All Modules Grid -->
  <section class="space-y-3">
    <div class="flex items-center justify-between">
      <h3 class="text-[14px] font-semibold text-ink">
        {isSimple ? '全部功能入口（已全部就绪）' : '10 大系统控制模块总览'}
      </h3>
      <span class="text-[11.5px] text-ink-subtle">
        按 <kbd class="rounded border border-border bg-panel px-1.5 py-0.5 font-mono text-[10.5px]">Ctrl+K</kbd> 快速搜索任意功能
      </span>
    </div>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
      {#each allModules as mod}
        <button
          type="button"
          onclick={() => appStore.navigate(mod.id)}
          class="group flex items-start gap-3 rounded-xl border border-border bg-panel p-4 text-left transition-colors hover:border-accent/45 cursor-pointer"
        >
          <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-accent/25 bg-accent-soft text-accent">
            <ModuleIcon route={mod.id} size={17} />
          </div>
          <div class="min-w-0 flex-1">
            <div class="flex items-center justify-between gap-2">
              <span class="truncate text-[13.5px] font-semibold text-ink">{mod.label}</span>
              {#if !isSimple}
                <span class="shrink-0 rounded bg-ok/15 px-1.5 py-0.5 text-[10px] font-medium text-ok">
                  {mod.code} · 已就绪
                </span>
              {/if}
            </div>
            <p class="mt-1 line-clamp-2 text-[12px] text-ink-subtle leading-relaxed">{mod.shortDesc}</p>
          </div>
          <ChevronRight size={14} class="mt-1 shrink-0 text-ink-subtle opacity-0 transition-opacity group-hover:opacity-100" />
        </button>
      {/each}
    </div>
  </section>

  <!-- Native Windows Tool Shortcuts (Hidden in simple mode footer or compact in expert mode) -->
  {#if !isSimple}
    <section class="rounded-xl border border-border bg-panel p-5">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <Rocket size={15} class="text-accent" />
          <h3 class="text-[13.5px] font-semibold text-ink">系统原生工具直达（白名单启动）</h3>
        </div>
        <div class="flex items-center gap-3 text-[11.5px] text-ink-subtle">
          <span>运行时长：{ov ? formatUptime(ov.uptimeSecs) : '—'}</span>
          <button
            type="button"
            onclick={() => appStore.navigate('audit')}
            class="inline-flex items-center gap-1 text-accent hover:underline cursor-pointer"
          >
            <History size={12.5} /> 审计回滚
          </button>
        </div>
      </div>
      <div class="mt-3 grid grid-cols-2 gap-2 sm:grid-cols-4">
        {#each quickTools as tool}
          <button
            type="button"
            onclick={() => void appStore.openNativeTool(tool.id, tool.label)}
            disabled={!appStore.inTauri}
            class="flex items-center justify-between gap-2 rounded-lg border border-border bg-panel-alt px-3 py-2 text-left transition-colors hover:border-border-strong hover:text-accent disabled:opacity-50 cursor-pointer"
          >
            <div class="min-w-0">
              <div class="truncate text-[12.5px] font-medium text-ink">{tool.label}</div>
              <div class="truncate font-mono text-[10px] text-ink-subtle">{tool.cmd}</div>
            </div>
            <ExternalLink size={12} class="shrink-0 text-ink-subtle" />
          </button>
        {/each}
      </div>
    </section>
  {:else}
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-dashed border-border bg-surface/50 px-4 py-3 text-[12px] text-ink-subtle">
      <span>已自动隐藏主板/系统版本号、底层电源标志、UAC 调试按钮与 Windows 原生控制台命令入口。</span>
      <button
        type="button"
        onclick={() => void appStore.setUiMode('expert')}
        class="shrink-0 font-medium text-accent hover:underline cursor-pointer"
      >
        需要时点此切换到专业模式 →
      </button>
    </div>
  {/if}
</div>

<!-- Create Custom Scene Profile Modal -->
{#if createOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
    onclick={(e) => {
      if (e.target === e.currentTarget) createOpen = false;
    }}
    onkeydown={(e) => {
      if (e.key === 'Escape') createOpen = false;
    }}
  >
    <div class="w-full max-w-md rounded-xl border border-border-strong bg-panel shadow-2xl" role="dialog" aria-modal="true">
      <div class="flex items-center justify-between border-b border-border px-5 py-3.5">
        <h3 class="text-[14.5px] font-semibold text-ink">新建我的快捷场景</h3>
        <button
          type="button"
          onclick={() => (createOpen = false)}
          class="rounded p-1 text-ink-subtle hover:bg-surface hover:text-ink cursor-pointer"
        >
          <X size={15} />
        </button>
      </div>
      <div class="space-y-3.5 p-5 text-[12.5px]">
        <div>
          <label class="mb-1 block font-medium text-ink" for="sc-p-name">场景名称 *</label>
          <input
            id="sc-p-name"
            bind:value={newName}
            maxlength="40"
            placeholder="例如：深夜看电影 / 专注写代码"
            class="w-full rounded-lg border border-border bg-surface px-3 py-1.5 text-ink outline-none focus:border-accent"
          />
        </div>
        <div>
          <label class="mb-1 block font-medium text-ink" for="sc-p-desc">一句话说明</label>
          <input
            id="sc-p-desc"
            bind:value={newDesc}
            maxlength="100"
            placeholder="例如：切换深色主题并保持屏幕常亮"
            class="w-full rounded-lg border border-border bg-surface px-3 py-1.5 text-ink outline-none focus:border-accent"
          />
        </div>
        <div class="grid grid-cols-2 gap-3">
          <div>
            <label class="mb-1 block font-medium text-ink" for="sc-p-plan">性能与省电模式</label>
            <select id="sc-p-plan" bind:value={newPowerPlan} class="w-full rounded-lg border border-border bg-surface px-2.5 py-1.5 text-ink outline-none">
              <option value="">保持不变</option>
              <option value="balanced">平衡（推荐）</option>
              <option value="high">高性能</option>
              <option value="saver">节能静音</option>
            </select>
          </div>
          <div>
            <label class="mb-1 block font-medium text-ink" for="sc-p-awake">临时防休眠</label>
            <select id="sc-p-awake" bind:value={newKeepAwake} class="w-full rounded-lg border border-border bg-surface px-2.5 py-1.5 text-ink outline-none">
              <option value="">保持不变</option>
              <option value="off">关闭（按时睡眠）</option>
              <option value="system_only">不睡眠（可息屏）</option>
              <option value="system_and_display">屏幕一直亮着</option>
            </select>
          </div>
        </div>
        <div class="grid grid-cols-2 gap-3">
          <div>
            <label class="mb-1 block font-medium text-ink" for="sc-p-vid">自动息屏（分钟）</label>
            <input
              id="sc-p-vid"
              bind:value={newVideoMins}
              type="number"
              min="0"
              placeholder="留空=不改，0=从不"
              class="w-full rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-ink outline-none focus:border-accent"
            />
          </div>
          <div>
            <label class="mb-1 block font-medium text-ink" for="sc-p-slp">自动睡眠（分钟）</label>
            <input
              id="sc-p-slp"
              bind:value={newSleepMins}
              type="number"
              min="0"
              placeholder="留空=不改，0=从不"
              class="w-full rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-ink outline-none focus:border-accent"
            />
          </div>
        </div>
        <div>
          <label class="mb-1 block font-medium text-ink" for="sc-p-thm">Windows 系统主题</label>
          <select id="sc-p-thm" bind:value={newWinTheme} class="w-full rounded-lg border border-border bg-surface px-2.5 py-1.5 text-ink outline-none">
            <option value="">保持不变</option>
            <option value="light">切换为浅色主题</option>
            <option value="dark">切换为深色主题</option>
          </select>
        </div>
      </div>
      <div class="flex justify-end gap-2 border-t border-border bg-panel-alt px-5 py-3">
        <button
          type="button"
          onclick={() => (createOpen = false)}
          class="rounded-lg border border-border bg-panel px-3 py-1.5 text-[12px] text-ink-muted hover:text-ink cursor-pointer"
        >
          取消
        </button>
        <button
          type="button"
          onclick={() => void saveCustomScene()}
          disabled={!!appStore.busyLabel}
          class="rounded-lg bg-accent px-4 py-1.5 text-[12px] font-medium text-accent-ink hover:opacity-90 cursor-pointer"
        >
          保存场景
        </button>
      </div>
    </div>
  </div>
{/if}
