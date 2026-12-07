<script lang="ts">
  import {
    Database,
    Download,
    Globe,
    Lock,
    Minimize2,
    Palette,
    Shield,
    Unlock,
    Upload,
  } from 'lucide-svelte';
  import ModeToggle from '../components/ModeToggle.svelte';
  import { api, formatApiError } from '../lib/api';
  import { formatBytes, formatCountdown } from '../lib/format';
  import { appStore } from '../lib/stores/app.svelte';
  import type { AppSettings, ElevationMode } from '../lib/types';

  let isSimple = $derived(appStore.settings.uiMode === 'simple');
  let backupBusy = $state(false);
  let fileInputEl = $state<HTMLInputElement | null>(null);

  async function exportConfig() {
    if (!appStore.inTauri) return;
    backupBusy = true;
    try {
      const json = await api.exportConfigBundle();
      const blob = new Blob([json], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `pc-control-backup-${new Date().toISOString().slice(0, 10)}.json`;
      a.click();
      URL.revokeObjectURL(url);
      appStore.pushToast('ok', '已导出全量配置备份（不含任何密码或敏感凭据）');
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      backupBusy = false;
    }
  }

  async function onImportFile(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    backupBusy = true;
    try {
      const text = await file.text();
      const res = await api.executeAction('settings.config.import', { bundleJson: text });
      await appStore.init();
      appStore.pushToast('ok', `${res.message}（可在审计页一键回滚）`);
    } catch (err) {
      appStore.pushToast('error', `导入失败：${formatApiError(err)}`);
    } finally {
      backupBusy = false;
      input.value = '';
    }
  }

  const ttlChoices = [
    { secs: 60, label: '1 分钟' },
    { secs: 180, label: '3 分钟' },
    { secs: 300, label: '5 分钟（推荐）' },
    { secs: 600, label: '10 分钟' },
    { secs: 1800, label: '30 分钟' },
  ];

  function patch(partial: Partial<AppSettings>) {
    void appStore.saveSettings({ ...appStore.settings, ...partial });
  }

  function setElevMode(mode: ElevationMode) {
    patch({ elevationMode: mode });
  }
</script>

<div class="mx-auto max-w-4xl space-y-4">
  <!-- Mode Header -->
  <section class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-panel px-5 py-4">
    <div class="space-y-0.5">
      <h2 class="text-[16px] font-semibold text-ink">
        {isSimple ? '软件设置' : '软件设置 · 专业模式'}
      </h2>
      <p class="text-[12.5px] text-ink-subtle">
        {isSimple
          ? '调整外观主题、界面难易度、关窗省内存与管理员弹窗频率。'
          : '配置 WebView2 销毁策略、按需提权命名管道超时、外观与本地 SQLite 存储信息。'}
      </p>
    </div>
    <ModeToggle />
  </section>

  <!-- Appearance & UI Mode -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
    <div class="flex items-center gap-2">
      <Palette size={16} class="text-accent" />
      <h3 class="text-[14.5px] font-semibold text-ink">界面模式与外观主题</h3>
    </div>
    <div class="grid grid-cols-1 gap-2.5 border-t border-border pt-4 sm:grid-cols-2">
      <button
        type="button"
        onclick={() => patch({ uiMode: 'simple' })}
        class="rounded-xl border p-3.5 text-left transition-colors cursor-pointer {appStore.settings.uiMode === 'simple'
          ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
          : 'border-border bg-panel-alt hover:border-border-strong'}"
      >
        <div class="text-[13.5px] font-semibold text-ink">简单模式（推荐）</div>
        <p class="mt-1 text-[12px] text-ink-subtle leading-relaxed">
          所有页面都用大白话解释每个选项，自动隐藏 GUID、注册表路径、命令行和底层硬件参数，带防误操作二次确认。
        </p>
      </button>
      <button
        type="button"
        onclick={() => patch({ uiMode: 'expert' })}
        class="rounded-xl border p-3.5 text-left transition-colors cursor-pointer {appStore.settings.uiMode === 'expert'
          ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
          : 'border-border bg-panel-alt hover:border-border-strong'}"
      >
        <div class="text-[13.5px] font-semibold text-ink">专业模式</div>
        <p class="mt-1 text-[12px] text-ink-subtle leading-relaxed">
          展示全部底层来源、原始键名、GUID、命令行参数、系统级任务与服务、JSON 快照对比和原始诊断日志。
        </p>
      </button>
    </div>
    <div class="grid grid-cols-3 gap-2.5 border-t border-border pt-4">
      {#each [
        { id: 'system', label: '跟随系统', desc: '自动匹配 Win11 深浅色' },
        { id: 'light', label: '浅色模式', desc: '白天明亮清爽' },
        { id: 'dark', label: '深色模式', desc: '夜间柔和护眼' },
      ] as t}
        <button
          type="button"
          onclick={() => patch({ theme: t.id as AppSettings['theme'] })}
          class="rounded-xl border px-3 py-2.5 text-left transition-colors cursor-pointer {appStore.settings.theme === t.id
            ? 'border-accent bg-accent-soft text-ink'
            : 'border-border bg-panel-alt text-ink-muted hover:border-border-strong hover:text-ink'}"
        >
          <div class="text-[12.5px] font-semibold text-ink">{t.label}</div>
          <div class="mt-0.5 text-[11px] text-ink-subtle">{t.desc}</div>
        </button>
      {/each}
    </div>
  </section>

  <!-- Tray & Memory -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
    <div class="flex items-center gap-2">
      <Minimize2 size={16} class="text-accent" />
      <h3 class="text-[14.5px] font-semibold text-ink">
        {isSimple ? '关窗习惯与省内存' : '托盘常驻与 WebView2 内存释放'}
      </h3>
    </div>

    <div class="flex items-start justify-between gap-4 border-t border-border pt-4">
      <div>
        <div class="text-[13px] font-medium text-ink">点右上角「×」时收到右下角托盘</div>
        <div class="text-[12px] text-ink-subtle">不会彻底退出软件，随时点托盘图标打开，右键还能快速切换场景或防休眠。</div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={appStore.settings.closeToTray}
        aria-label="点关闭按钮收到托盘"
        onclick={() => patch({ closeToTray: !appStore.settings.closeToTray })}
        class="relative mt-0.5 inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer {appStore.settings.closeToTray ? 'bg-accent' : 'bg-border-strong'}"
      >
        <span class="inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition-transform {appStore.settings.closeToTray ? 'translate-x-5.5' : 'translate-x-0.5'}"></span>
      </button>
    </div>

    <div class="flex items-start justify-between gap-4 border-t border-border pt-4 {appStore.settings.closeToTray ? '' : 'opacity-50'}">
      <div>
        <div class="flex items-center gap-2 text-[13px] font-medium text-ink">
          <span>{isSimple ? '收到托盘时自动释放界面内存' : '转入托盘时销毁 WebView2 窗口（极致省内存）'}</span>
          <span class="rounded-full bg-ok/15 px-2 py-0.5 text-[10px] font-medium text-ok">推荐</span>
        </div>
        <div class="text-[12px] text-ink-subtle">
          {isSimple
            ? '平时挂在后台只占约 2–3 MB 内存，完全不卡电脑；点托盘图标时 1 秒重新打开窗口。'
            : '开启后关窗会彻底销毁 WebView2，后台仅留纯 Rust 托盘进程（私有内存 ~2.2 MB）；单击托盘即时重建窗口。'}
        </div>
      </div>
      <button
        type="button"
        role="switch"
        disabled={!appStore.settings.closeToTray}
        aria-checked={appStore.settings.destroyWebviewOnClose}
        aria-label="收到托盘释放内存"
        onclick={() => patch({ destroyWebviewOnClose: !appStore.settings.destroyWebviewOnClose })}
        class="relative mt-0.5 inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer disabled:cursor-not-allowed {appStore.settings.destroyWebviewOnClose ? 'bg-accent' : 'bg-border-strong'}"
      >
        <span class="inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition-transform {appStore.settings.destroyWebviewOnClose ? 'translate-x-5.5' : 'translate-x-0.5'}"></span>
      </button>
    </div>
  </section>

  <!-- On-Demand UAC Elevation -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <Shield size={16} class="text-accent" />
        <h3 class="text-[14.5px] font-semibold text-ink">
          {isSimple ? '管理员确认弹窗频率' : '按需提权（UAC）策略'}
        </h3>
      </div>
      <div class="flex items-center gap-2">
        {#if appStore.elevation.active && !appStore.elevation.isSelfElevated}
          <span class="font-mono text-[11.5px] text-ok">
            {isSimple ? `已授权 · 剩余 ${formatCountdown(appStore.elevation.remainingSecs)}` : `Worker PID ${appStore.elevation.workerPid} · 剩余 ${formatCountdown(appStore.elevation.remainingSecs)}`}
          </span>
          <button type="button" onclick={() => void appStore.lockElevation()} class="flex items-center gap-1 rounded-md border border-border bg-panel-alt px-2.5 py-1 text-[12px] font-medium text-ink hover:border-danger/50 hover:text-danger cursor-pointer">
            <Lock size={12.5} /><span>立即锁定</span>
          </button>
        {:else if !appStore.elevation.isSelfElevated && !isSimple}
          <button type="button" onclick={() => void appStore.unlockElevation()} disabled={!appStore.inTauri || !!appStore.busyLabel} class="flex items-center gap-1 rounded-md border border-border bg-panel-alt px-2.5 py-1 text-[12px] font-medium text-ink hover:border-accent cursor-pointer disabled:opacity-50">
            <Unlock size={12.5} /><span>手动解锁授权窗</span>
          </button>
        {/if}
      </div>
    </div>

    <div class="grid grid-cols-1 gap-2.5 border-t border-border pt-4 sm:grid-cols-2">
      <button
        type="button"
        onclick={() => setElevMode('window')}
        class="rounded-xl border p-3.5 text-left transition-colors cursor-pointer {appStore.settings.elevationMode === 'window'
          ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
          : 'border-border bg-panel-alt hover:border-border-strong'}"
      >
        <div class="text-[13px] font-semibold text-ink">{isSimple ? '短时间内免重复弹窗（推荐）' : '短时授权窗（推荐）'}</div>
        <p class="mt-1 text-[11.5px] text-ink-subtle leading-relaxed">
          {isSimple
            ? '点一次“是”之后，几分钟内连续改多个设置不用反复弹窗确认，闲置后自动收回权限。'
            : '弹一次 UAC 后在空闲超时前复用受保护命名管道 Worker；主程序退出时自动销毁。'}
        </p>
      </button>

      <button
        type="button"
        onclick={() => setElevMode('single')}
        class="rounded-xl border p-3.5 text-left transition-colors cursor-pointer {appStore.settings.elevationMode === 'single'
          ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
          : 'border-border bg-panel-alt hover:border-border-strong'}"
      >
        <div class="text-[13px] font-semibold text-ink">{isSimple ? '每次修改都弹窗确认（最严格）' : '严格单次授权'}</div>
        <p class="mt-1 text-[11.5px] text-ink-subtle leading-relaxed">
          {isSimple
            ? '每次修改系统级设置完成后立刻收回权限，适合很少改动、追求最高安全感。'
            : '每次特权操作独立提权并在执行结束后立即退出 Worker 进程。'}
        </p>
      </button>
    </div>

    {#if appStore.settings.elevationMode === 'window'}
      <div class="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-3.5 text-[12.5px]">
        <span class="text-ink-muted">{isSimple ? '闲置多久后自动锁定权限' : '授权窗空闲自动退出时长'}</span>
        <div class="flex flex-wrap gap-1.5">
          {#each ttlChoices as c}
            <button
              type="button"
              onclick={() => patch({ elevationTtlSecs: c.secs })}
              class="rounded-md px-2.5 py-1 text-[12px] font-medium cursor-pointer {appStore.settings.elevationTtlSecs === c.secs
                ? 'bg-accent text-accent-ink'
                : 'bg-surface text-ink-muted ring-1 ring-border hover:text-ink'}"
            >
              {c.label}
            </button>
          {/each}
        </div>
      </div>
    {/if}

    {#if !isSimple}
      <div class="rounded-lg border border-border bg-surface/70 px-3.5 py-2.5 text-[11.5px] text-ink-subtle leading-relaxed">
        安全边界：提权 Worker 以 <code class="font-mono text-ink-muted">--elevated-worker</code> 无头模式启动（无 WebView2），命名管道启用 <code class="font-mono text-ink-muted">PIPE_REJECT_REMOTE_CLIENTS</code>、SDDL 仅允许 SYSTEM/Administrators/当前用户 SID、强校验父进程 PID 与 32 字节一次性 CSPRNG Token，且仅接受强类型白名单 Action，禁止任意 shell 命令透传。
      </div>
    {/if}
  </section>

  <!-- Config Backup Export / Import -->
  <section class="rounded-xl border border-border bg-panel p-5 space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h3 class="text-[14px] font-semibold text-ink">配置备份与迁移（JSON 导入 / 导出）</h3>
        <p class="mt-0.5 text-[12px] text-ink-subtle">
          一键导出软件设置、常用收藏、外部绿色工具箱、自定义场景、WOL 目标、显示器预设与效率模式白名单；导入前会自动创建快照，支持一键回滚。
        </p>
      </div>
      <div class="flex items-center gap-2">
        <input
          bind:this={fileInputEl}
          type="file"
          accept=".json,application/json"
          onchange={onImportFile}
          class="hidden"
        />
        <button
          type="button"
          onclick={exportConfig}
          disabled={backupBusy || !appStore.inTauri}
          class="flex items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent disabled:opacity-50 cursor-pointer"
        >
          <Download size={13.5} />
          <span>导出备份</span>
        </button>
        <button
          type="button"
          onclick={() => fileInputEl?.click()}
          disabled={backupBusy || !appStore.inTauri}
          class="flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-[12px] font-medium text-white hover:opacity-90 disabled:opacity-50 cursor-pointer"
        >
          <Upload size={13.5} />
          <span>导入备份</span>
        </button>
      </div>
    </div>
  </section>

  <!-- Storage & LAN API (Expert mode only) -->
  {#if !isSimple}
    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <section class="rounded-xl border border-border bg-panel p-5 space-y-2.5">
        <div class="flex items-center gap-2">
          <Database size={16} class="text-accent" />
          <h3 class="text-[14px] font-semibold text-ink">本地 SQLite 存储</h3>
        </div>
        <div class="space-y-1.5 border-t border-border pt-3 text-[12px]">
          <div class="text-ink-subtle">数据库路径</div>
          <div class="break-all rounded bg-surface px-2.5 py-1.5 font-mono text-[11px] text-ink-muted ring-1 ring-border">
            {appStore.overview?.dbPath ?? '%LOCALAPPDATA%\\PCControl\\pc_control.db'}
          </div>
          <div class="flex justify-between pt-1 text-ink-subtle">
            <span>文件大小</span>
            <span class="font-mono text-ink">{appStore.overview ? formatBytes(appStore.overview.dbSizeBytes) : '—'}</span>
          </div>
          <div class="flex justify-between text-ink-subtle">
            <span>审计日志 / 快照</span>
            <span class="font-mono text-ink">{appStore.overview ? `${appStore.overview.auditCount} / ${appStore.overview.snapshotCount}` : '—'}</span>
          </div>
        </div>
      </section>

      <section class="rounded-xl border border-border bg-panel p-5 space-y-2.5">
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-2">
            <Globe size={16} class="text-accent" />
            <h3 class="text-[14px] font-semibold text-ink">局域网 Web 接口（预留）</h3>
          </div>
          <span class="rounded bg-surface px-2 py-0.5 text-[10.5px] text-ink-subtle ring-1 ring-border">默认关闭</span>
        </div>
        <p class="border-t border-border pt-3 text-[12px] text-ink-subtle leading-relaxed">
          核心 <code class="font-mono text-ink-muted">ActionEngine</code> 已与 Tauri UI 解耦，当前版本不监听任何本地或局域网端口，确保零额外攻击面。
        </p>
      </section>
    </div>
  {:else}
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-dashed border-border bg-surface/50 px-4 py-3 text-[12px] text-ink-subtle">
      <span>所有配置与撤销备份都仅保存在你本机电脑上，不会联网上传，也不会开放任何网络端口。</span>
      <button type="button" onclick={() => void appStore.setUiMode('expert')} class="shrink-0 font-medium text-accent hover:underline cursor-pointer">
        查看数据库路径与安全详情 →
      </button>
    </div>
  {/if}
</div>
