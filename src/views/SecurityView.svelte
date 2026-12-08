<script lang="ts">
  import { onMount } from 'svelte';
  import {
    BellOff,
    Check,
    Clock,
    FolderOpen,
    FolderPlus,
    Lock,
    Pause,
    Play,
    RefreshCw,
    Save,
    Shield,
    ShieldAlert,
    ShieldCheck,
    Trash2,
  } from 'lucide-svelte';
  import ModeToggle from '../components/ModeToggle.svelte';
  import CertBlockerPanel from '../components/panels/CertBlockerPanel.svelte';
  import { api, formatApiError } from '../lib/api';
  import { appStore } from '../lib/stores/app.svelte';
  import type { RecommendedDefenderExclusion, SecuritySnapshot } from '../lib/types';

  let secData = $state<SecuritySnapshot | null>(null);
  let loading = $state(false);
  let startHour = $state(8);
  let endHour = $state(23);
  let noAutoReboot = $state(false);
  let screenLockMins = $state(0);
  let newExclPath = $state('');
  let recExcls = $state<RecommendedDefenderExclusion[]>([]);
  let confirmUacLevel = $state<number | null>(null);
  let defenderEl = $state<HTMLElement | null>(null);
  let certEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    void appStore.tabRequestNonce;
    const req = appStore.consumeTabFor('security');
    if (req === 'certs') {
      queueMicrotask(() => certEl?.scrollIntoView({ behavior: 'smooth', block: 'start' }));
    } else if (req === 'defender') {
      queueMicrotask(() => defenderEl?.scrollIntoView({ behavior: 'smooth', block: 'start' }));
    }
  });

  let isSimple = $derived(appStore.settings.uiMode === 'simple');

  const uacLevels = [
    {
      level: 3,
      title: '始终通知（最严格）',
      badge: '高安全',
      badgeCls: 'bg-accent-soft text-accent',
      desc: '不管是软件还是你自己改 Windows 设置，都会暗屏弹窗确认。',
    },
    {
      level: 2,
      title: '默认推荐（平衡）',
      badge: '最推荐',
      badgeCls: 'bg-ok/15 text-ok',
      desc: '只在程序尝试修改系统时暗屏弹窗确认，日常最安心也不烦人。',
    },
    {
      level: 1,
      title: '仅弹窗不暗屏',
      badge: '较宽松',
      badgeCls: 'bg-warn/15 text-warn',
      desc: '同样会提示确认，但屏幕不会变暗（如果黑屏闪烁卡顿可选这项）。',
    },
    {
      level: 0,
      title: '从不通知（不推荐）',
      badge: '高风险',
      badgeCls: 'bg-danger/15 text-danger',
      desc: '关闭所有管理员确认弹窗，恶意软件可能静默修改系统。',
    },
  ];

  const privacyItems: {
    key: keyof SecuritySnapshot['privacy'];
    title: string;
    desc: string;
    goodState: 'on' | 'off' | 'any';
    badge?: string;
  }[] = [
    {
      key: 'clipboardHistory',
      title: '剪贴板历史记录 (Win + V)',
      desc: '自动记住最近复制过的多条文字和截图，按 Win+V 随时粘贴历史内容。',
      goodState: 'on',
      badge: '强烈推荐',
    },
    {
      key: 'quietNotifications',
      title: '系统横幅通知静音（勿扰）',
      desc: '开启后不再在屏幕右下角弹出打扰性的系统通知横幅。',
      goodState: 'any',
    },
    {
      key: 'startRecommendations',
      title: '开始菜单应用推荐与广告',
      desc: '微软在开始菜单里推送的推广应用和提示，一般建议关闭更清爽。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'lockScreenTips',
      title: '锁屏界面趣闻与小提示',
      desc: '锁屏壁纸上显示的文字提示与资讯链接，关闭后锁屏更干净。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'windowsTips',
      title: 'Windows 使用技巧弹窗',
      desc: '偶尔弹出的系统功能推广建议，不需要时可关闭。',
      goodState: 'off',
    },
    {
      key: 'advertisingId',
      title: '个性化广告追踪 ID',
      desc: '允许应用使用设备广告 ID 展示定向广告，注重隐私建议关闭。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'gameBarEnabled',
      title: 'Xbox Game Bar 后台录制',
      desc: '不用 Win+G 录屏的话，关掉可减少游戏时的轻微后台开销。',
      goodState: 'any',
    },
    {
      key: 'bingSearchEnabled',
      title: '开始菜单 Bing 网页搜索建议',
      desc: '关闭后按 Win 键搜索只查本机软件和文件，速度更快、不弹网页热搜（重启桌面生效）。',
      goodState: 'off',
      badge: '强烈建议关闭',
    },
    {
      key: 'copilotEnabled',
      title: 'Windows Copilot AI 入口',
      desc: '禁用系统级 Copilot 侧边栏策略（国内网络通常不可用，关闭更清爽）。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'recallEnabled',
      title: 'Windows Recall AI 屏幕快照',
      desc: '禁止系统定期截屏记录操作历史用于 AI 回溯，保护隐私与磁盘寿命。',
      goodState: 'off',
      badge: '隐私推荐关闭',
    },
    {
      key: 'explorerSyncAds',
      title: '资源管理器 OneDrive 推广横幅',
      desc: '去掉文件资源管理器顶部弹出的 OneDrive 备份/会员订阅提示条。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'settingsAds',
      title: 'Windows 设置页推广与推荐内容',
      desc: '隐藏系统「设置」中的微软账号、Office 365 和 Game Pass 推荐卡片。',
      goodState: 'off',
      badge: '建议关闭',
    },
    {
      key: 'tailoredExperiences',
      title: '基于诊断数据的个性化推荐',
      desc: '不允许微软用你的使用习惯数据来推送提示和广告建议。',
      goodState: 'off',
    },
  ];

  const lockPresets = [
    { mins: 0, label: '不自动屏保锁屏' },
    { mins: 5, label: '5 分钟' },
    { mins: 10, label: '10 分钟' },
    { mins: 15, label: '15 分钟' },
    { mins: 30, label: '30 分钟' },
    { mins: 60, label: '1 小时' },
  ];

  async function refresh() {
    if (!appStore.inTauri) return;
    loading = true;
    try {
      const snap = await api.getSecuritySnapshot();
      secData = snap;
      startHour = snap.windowsUpdate.activeHoursStart;
      endHour = snap.windowsUpdate.activeHoursEnd;
      noAutoReboot = snap.windowsUpdate.noAutoRebootWithUsers;
      screenLockMins = Math.round((snap.login.screenLockTimeoutSecs || 0) / 60);
      confirmUacLevel = null;
      void refreshRecExcls(snap.defender.exclusionPaths);
    } catch (err) {
      appStore.pushToast('error', `读取安全与更新策略失败：${formatApiError(err)}`);
    } finally {
      loading = false;
    }
  }

  async function pauseUpdates(days: number) {
    appStore.busyLabel = days === 0 ? '正在恢复 Windows 自动更新…' : `正在暂停更新 ${days} 天…`;
    try {
      const res = await api.executeAction('security.update.pause', { days });
      await Promise.all([refresh(), appStore.refreshElevation()]);
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function saveUpdatePolicy() {
    appStore.busyLabel = '正在保存更新活跃时间与防重启策略…';
    try {
      const res = await api.executeAction('security.update.policy', {
        activeHoursStart: Number(startHour),
        activeHoursEnd: Number(endHour),
        noAutoRebootWithUsers: noAutoReboot,
      });
      await Promise.all([refresh(), appStore.refreshElevation()]);
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function setUacLevel(level: number) {
    confirmUacLevel = null;
    appStore.busyLabel = '正在调整管理员确认弹窗等级…';
    try {
      const res = await api.executeAction('security.uac.set', { level });
      await Promise.all([refresh(), appStore.refreshElevation()]);
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function refreshRecExcls(existing: string[]) {
    if (!appStore.inTauri) return;
    try {
      recExcls = await api.listRecommendedDefenderExclusions(existing);
    } catch {
      // ignore
    }
  }

  async function pickDefenderFolder() {
    if (!appStore.inTauri) return;
    try {
      const picked = await api.pickPathDialog({
        pickFolder: true,
        title: '选择要加入 Windows Defender 排除项的目录',
      });
      if (picked) newExclPath = picked;
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    }
  }

  async function loadDefenderElevated() {
    appStore.busyLabel = '正在以管理员权限读取杀毒排除目录…';
    try {
      const info = await api.queryDefenderElevated();
      if (secData) secData = { ...secData, defender: info };
      await Promise.all([appStore.refreshElevation(), refreshRecExcls(info.exclusionPaths)]);
      appStore.pushToast('ok', '已刷新 Defender 排除目录列表');
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function modifyDefenderExcl(op: 'add' | 'remove', path: string) {
    const clean = path.trim().replace(/^"+|"+$/g, '');
    if (!clean) {
      appStore.pushToast('warn', '请输入完整的文件夹绝对路径（如 D:\\Code）');
      return;
    }
    appStore.busyLabel = `${op === 'add' ? '正在添加' : '正在移除'}杀毒排除目录…`;
    try {
      const res = await api.executeAction('security.defender.exclusion', { op, path: clean });
      if (op === 'add') newExclPath = '';
      await loadDefenderElevated();
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function togglePrivacy(key: string, enabled: boolean) {
    try {
      const res = await api.executeAction('security.privacy.set', { key, enabled });
      await refresh();
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    }
  }

  async function togglePolicyTweak(key: 'telemetryMinimal' | 'deviceMetadataBlocked', enabled: boolean) {
    appStore.busyLabel = '正在应用系统级隐私策略（需管理员）…';
    try {
      const res = await api.executeAction('security.policy_tweak.set', { key, enabled });
      await Promise.all([refresh(), appStore.refreshElevation(), appStore.refreshAudits()]);
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    } finally {
      appStore.busyLabel = null;
    }
  }

  async function saveScreenLock() {
    try {
      const res = await api.executeAction('security.screen_lock.set', {
        timeoutSecs: Math.max(0, Number(screenLockMins) || 0) * 60,
        secure: true,
      });
      await refresh();
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('warn', formatApiError(err));
    }
  }

  onMount(() => {
    void refresh();
  });
</script>

<div class="mx-auto {isSimple ? 'max-w-5xl space-y-4' : 'max-w-6xl space-y-5'}">
  <!-- Header -->
  <section class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-panel px-5 py-4">
    <div class="space-y-0.5">
      {#if isSimple}
        <h2 class="text-[16px] font-semibold text-ink">
          安全、Windows 更新与隐私勿扰
        </h2>
        <p class="text-[12.5px] text-ink-subtle">
          可以临时暂停烦人的系统更新、防止更新后半夜自动重启、关掉系统广告推荐，所有改动都可一键撤销。
        </p>
      {:else}
        <h2 class="text-[15.5px] font-semibold text-ink">安全与更新策略 · 专业模式（Update / UAC / Defender / 隐私）</h2>
        <p class="text-[12px] text-ink-subtle">
          完整显示 UAC 注册表值、Windows Update 暂停期限与组策略防重启、Microsoft Defender 排除路径（拦截盘符根目录与系统目录）。
        </p>
      {/if}
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <ModeToggle />
      <button type="button" onclick={() => { api.invalidateCache('security:'); void refresh(); }} disabled={loading || !appStore.inTauri} class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 text-[12px] font-medium text-ink-muted hover:text-ink cursor-pointer">
        <RefreshCw size={13.5} class={loading ? 'animate-spin' : ''} /><span>刷新</span>
      </button>
    </div>
  </section>

  {#if !secData}
    <div class="rounded-xl border border-border bg-panel py-14 text-center text-[13px] text-ink-subtle">正在读取系统安全与更新策略…</div>
  {:else}
    <!-- 1. Windows Update Pause & Anti-Auto-Reboot -->
    <section class="rounded-xl border border-border bg-panel p-5 space-y-4">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div class="space-y-0.5">
          <div class="flex items-center gap-2">
            <Clock size={16} class="text-accent" />
            <h3 class="text-[14.5px] font-semibold text-ink">Windows 系统更新控制</h3>
            {#if secData.windowsUpdate.pausedUntil}
              <span class="rounded-full bg-warn/15 px-2.5 py-0.5 text-[10.5px] font-medium text-warn">
                已暂停至 {secData.windowsUpdate.pausedUntil}
              </span>
            {:else}
              <span class="rounded-full bg-ok/15 px-2.5 py-0.5 text-[10.5px] font-medium text-ok">正常自动更新</span>
            {/if}
          </div>
          <p class="text-[12px] text-ink-subtle">
            不建议彻底破坏更新服务；用微软官方「暂停更新」最安全，到期或随时都可以一键恢复。
          </p>
        </div>

        <div class="flex flex-wrap gap-1.5 text-[12px]">
          <button type="button" onclick={() => void pauseUpdates(7)} disabled={!!appStore.busyLabel} class="flex items-center gap-1 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 font-medium text-ink hover:border-accent/50 cursor-pointer"><Pause size={12} /><span>暂停 7 天</span></button>
          <button type="button" onclick={() => void pauseUpdates(14)} disabled={!!appStore.busyLabel} class="flex items-center gap-1 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 font-medium text-ink hover:border-accent/50 cursor-pointer"><Pause size={12} /><span>暂停 14 天</span></button>
          <button type="button" onclick={() => void pauseUpdates(35)} disabled={!!appStore.busyLabel} class="flex items-center gap-1 rounded-lg border border-border bg-panel-alt px-2.5 py-1.5 font-medium text-ink hover:border-warn/50 cursor-pointer"><Pause size={12} /><span>暂停 35 天</span></button>
          {#if secData.windowsUpdate.pausedUntil}
            <button type="button" onclick={() => void pauseUpdates(0)} disabled={!!appStore.busyLabel} class="flex items-center gap-1 rounded-lg bg-accent px-3 py-1.5 font-medium text-accent-ink cursor-pointer"><Play size={12} /><span>立即恢复</span></button>
          {/if}
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 border-t border-border pt-4 text-[12.5px]">
        <div class="flex flex-wrap items-center gap-3">
          <span class="text-ink-muted">平时用电脑的时间段（不打扰重启）：</span>
          <select bind:value={startHour} class="rounded-lg border border-border bg-surface px-2 py-1 font-mono text-ink outline-none">
            {#each Array.from({ length: 24 }, (_, i) => i) as h}
              <option value={h}>{String(h).padStart(2, '0')}:00</option>
            {/each}
          </select>
          <span class="text-ink-subtle">到</span>
          <select bind:value={endHour} class="rounded-lg border border-border bg-surface px-2 py-1 font-mono text-ink outline-none">
            {#each Array.from({ length: 24 }, (_, i) => i) as h}
              <option value={h}>{String(h).padStart(2, '0')}:00</option>
            {/each}
          </select>
        </div>

        <label class="flex items-center gap-2 text-ink cursor-pointer">
          <input type="checkbox" bind:checked={noAutoReboot} class="h-4 w-4 accent-accent cursor-pointer" />
          <span>禁止更新后在已登录时擅自自动重启</span>
        </label>

        <button type="button" onclick={() => void saveUpdatePolicy()} disabled={!!appStore.busyLabel} class="flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1.5 text-[12px] font-medium text-accent-ink cursor-pointer">
          <Save size={13.5} /><span>保存更新策略</span>
        </button>
      </div>
    </section>

    <!-- 2. Privacy & Do Not Disturb -->
    <section class="overflow-hidden rounded-xl border border-border bg-panel">
      <div class="border-b border-border px-5 py-3.5">
        <div class="flex items-center gap-2">
          <BellOff size={16} class="text-accent" />
          <h3 class="text-[14.5px] font-semibold text-ink">隐私清理、去推荐与通知勿扰</h3>
        </div>
        <p class="text-[12px] text-ink-subtle">关掉 Windows 自带的小广告与推荐提示，免管理员弹窗，即时生效。</p>
      </div>
      <div class="divide-y divide-border">
        {#each privacyItems as item (item.key)}
          {@const on = secData.privacy[item.key]}
          <div class="flex items-center justify-between gap-4 px-5 py-3.5 hover:bg-panel-alt/60">
            <div class="space-y-0.5">
              <div class="flex flex-wrap items-center gap-1.5">
                <span class="text-[13.5px] font-semibold text-ink">{item.title}</span>
                {#if item.badge}
                  <span class="rounded-full px-2 py-0.5 text-[10px] font-medium {item.goodState === 'on' ? 'bg-ok/15 text-ok' : 'bg-warn/15 text-warn'}">
                    {item.badge}
                  </span>
                {/if}
              </div>
              <p class="text-[12px] text-ink-muted">{item.desc}</p>
            </div>
            <div class="flex shrink-0 items-center gap-2.5">
              <span class="hidden text-[11.5px] sm:inline {on ? 'text-accent' : 'text-ink-subtle'}">{on ? '已开启' : '已关闭'}</span>
              <button
                type="button"
                role="switch"
                aria-checked={on}
                aria-label={item.title}
                onclick={() => void togglePrivacy(item.key, !on)}
                class="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer {on ? 'bg-accent' : 'bg-border-strong'}"
              >
                <span class="inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition-transform {on ? 'translate-x-5.5' : 'translate-x-0.5'}"></span>
              </button>
            </div>
          </div>
        {/each}

        <!-- Elevated machine-wide telemetry & device metadata policies -->
        <div class="flex items-center justify-between gap-4 bg-surface/35 px-5 py-3.5 hover:bg-panel-alt/60">
          <div class="space-y-0.5">
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="text-[13.5px] font-semibold text-ink">将 Windows 诊断遥测上报降至最低</span>
              <span class="rounded-full bg-ok/15 px-2 py-0.5 text-[10px] font-medium text-ok">隐私加固</span>
              <span class="rounded bg-warn/15 px-1.5 py-0.5 text-[10px] text-warn">需管理员</span>
            </div>
            <p class="text-[12px] text-ink-muted">通过微软官方组策略将诊断数据收集降至最低档（可随时一键还原）。</p>
            {#if !isSimple}
              <div class="font-mono text-[10.5px] text-ink-subtle">HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection\AllowTelemetry</div>
            {/if}
          </div>
          <div class="flex shrink-0 items-center gap-2.5">
            <span class="hidden text-[11.5px] sm:inline {secData.policyTweaks.telemetryMinimal ? 'text-accent' : 'text-ink-subtle'}">
              {secData.policyTweaks.telemetryMinimal ? '已最小化' : '系统默认'}
            </span>
            <button
              type="button"
              role="switch"
              aria-checked={secData.policyTweaks.telemetryMinimal}
              aria-label="将 Windows 诊断遥测上报降至最低"
              onclick={() => secData && void togglePolicyTweak('telemetryMinimal', !secData.policyTweaks.telemetryMinimal)}
              class="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer {secData.policyTweaks.telemetryMinimal ? 'bg-accent' : 'bg-border-strong'}"
            >
              <span class="inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition-transform {secData.policyTweaks.telemetryMinimal ? 'translate-x-5.5' : 'translate-x-0.5'}"></span>
            </button>
          </div>
        </div>

        <div class="flex items-center justify-between gap-4 bg-surface/35 px-5 py-3.5 hover:bg-panel-alt/60">
          <div class="space-y-0.5">
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="text-[13.5px] font-semibold text-ink">禁止插硬件时自动安装厂商 App</span>
              <span class="rounded-full bg-accent-soft px-2 py-0.5 text-[10px] font-medium text-accent">防全家桶</span>
              <span class="rounded bg-warn/15 px-1.5 py-0.5 text-[10px] text-warn">需管理员</span>
            </div>
            <p class="text-[12px] text-ink-muted">关闭 Device Metadata 联网下载，防止插入鼠标、打印机或主板驱动更新时自动弹出厂商推广软件。</p>
            {#if !isSimple}
              <div class="font-mono text-[10.5px] text-ink-subtle">HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Device Metadata\PreventDeviceMetadataFromNetwork</div>
            {/if}
          </div>
          <div class="flex shrink-0 items-center gap-2.5">
            <span class="hidden text-[11.5px] sm:inline {secData.policyTweaks.deviceMetadataBlocked ? 'text-accent' : 'text-ink-subtle'}">
              {secData.policyTweaks.deviceMetadataBlocked ? '已禁止' : '允许默认'}
            </span>
            <button
              type="button"
              role="switch"
              aria-checked={secData.policyTweaks.deviceMetadataBlocked}
              aria-label="禁止插硬件时自动安装厂商 App"
              onclick={() => secData && void togglePolicyTweak('deviceMetadataBlocked', !secData.policyTweaks.deviceMetadataBlocked)}
              class="relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors cursor-pointer {secData.policyTweaks.deviceMetadataBlocked ? 'bg-accent' : 'bg-border-strong'}"
            >
              <span class="inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition-transform {secData.policyTweaks.deviceMetadataBlocked ? 'translate-x-5.5' : 'translate-x-0.5'}"></span>
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- 3. Screen Lock & UAC Level -->
    <div class="grid grid-cols-1 gap-4 lg:grid-cols-3">
      <section class="rounded-xl border border-border bg-panel p-5 space-y-3">
        <div class="flex items-center gap-2">
          <Lock size={16} class="text-accent" />
          <h3 class="text-[14px] font-semibold text-ink">离开自动锁屏</h3>
        </div>
        <p class="text-[12px] text-ink-subtle">
          睡眠唤醒需要密码：<strong>{secData.login.requirePasswordOnWake ? '已开启' : '已关闭'}</strong>
          （可在<button type="button" onclick={() => appStore.navigate('power')} class="mx-0.5 text-accent underline cursor-pointer">电源页</button>修改）。
        </p>
        <div class="space-y-1.5 pt-1 text-[12px]">
          <label class="block text-ink-muted" for="sl-mins">空闲多久后触发屏保锁屏</label>
          <select id="sl-mins" bind:value={screenLockMins} class="w-full rounded-lg border border-border bg-surface px-2.5 py-1.5 text-ink outline-none">
            {#each lockPresets as lp}
              <option value={lp.mins}>{lp.label}</option>
            {/each}
          </select>
        </div>
        <button type="button" onclick={() => void saveScreenLock()} class="w-full rounded-lg border border-border bg-panel-alt px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent cursor-pointer">
          保存锁屏时间
        </button>
      </section>

      <section class="rounded-xl border border-border bg-panel p-5 space-y-3 lg:col-span-2">
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2">
            <Shield size={16} class="text-accent" />
            <h3 class="text-[14px] font-semibold text-ink">
              {isSimple ? '系统管理员弹窗保护等级' : 'UAC 用户账户控制等级'}
            </h3>
          </div>
          {#if !isSimple}
            <span class="font-mono text-[11px] text-ink-subtle">
              Consent={secData.uac.consentPromptAdmin} · SecureDesktop={secData.uac.promptOnSecureDesktop}
            </span>
          {/if}
        </div>
        <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          {#each uacLevels as u (u.level)}
            {@const cur = secData.uac.level === u.level}
            <button
              type="button"
              onclick={() => {
                if (cur) return;
                if (u.level === 0) confirmUacLevel = 0;
                else void setUacLevel(u.level);
              }}
              disabled={!!appStore.busyLabel}
              class="rounded-xl border p-3 text-left transition-all cursor-pointer {cur
                ? 'border-accent bg-accent-soft ring-1 ring-accent/25'
                : 'border-border bg-panel-alt hover:border-border-strong'}"
            >
              <div class="flex items-center justify-between gap-2">
                <span class="text-[12.5px] font-semibold text-ink">{u.title}</span>
                <span class="shrink-0 rounded-full px-2 py-0.5 text-[10px] font-medium {cur ? 'bg-accent text-accent-ink' : u.badgeCls}">
                  {cur ? '当前' : u.badge}
                </span>
              </div>
              <p class="mt-1 text-[11px] leading-relaxed text-ink-subtle">{u.desc}</p>
            </button>
          {/each}
        </div>

        {#if confirmUacLevel === 0}
          <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-danger/45 bg-danger/10 px-3.5 py-2.5 text-[12px]">
            <div class="flex items-center gap-2 text-ink">
              <ShieldAlert size={15} class="shrink-0 text-danger" />
              <span><strong>高风险提醒：</strong>关闭所有管理员确认弹窗会显著降低系统安全性，确定要设为「从不通知」吗？</span>
            </div>
            <div class="flex gap-2">
              <button type="button" onclick={() => (confirmUacLevel = null)} class="rounded border border-border bg-panel px-2.5 py-1 text-[11.5px] cursor-pointer">保持安全</button>
              <button type="button" onclick={() => void setUacLevel(0)} class="rounded bg-danger px-2.5 py-1 text-[11.5px] font-medium text-white cursor-pointer">仍要关闭</button>
            </div>
          </div>
        {/if}
      </section>
    </div>

    <!-- 4. Microsoft Defender Exclusion Folders -->
    <section bind:this={defenderEl} class="rounded-xl border border-border bg-panel p-5 space-y-3.5">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="space-y-0.5">
          <div class="flex items-center gap-2">
            <ShieldCheck size={16} class="text-accent" />
            <h3 class="text-[14.5px] font-semibold text-ink">
              {isSimple ? 'Windows 杀毒软件白名单目录（防编译卡顿）' : 'Microsoft Defender 排除目录管理'}
            </h3>
            {#if secData.defender.realTimeEnabled !== null}
              <span class="rounded-full px-2 py-0.5 text-[10px] font-medium {secData.defender.realTimeEnabled ? 'bg-ok/15 text-ok' : 'bg-warn/15 text-warn'}">
                实时防护：{secData.defender.realTimeEnabled ? '运行中' : '未开启'}
              </span>
            {/if}
          </div>
          <p class="text-[12px] text-ink-subtle">
            可以把自己信任的代码仓库或编译缓存文件夹加入白名单以提速；已内置安全锁，禁止排除整个盘符（如 <code class="font-mono">C:\</code>）或系统目录。
          </p>
        </div>
        <button type="button" onclick={() => void loadDefenderElevated()} disabled={!!appStore.busyLabel} class="rounded-lg border border-border bg-panel-alt px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent/50 cursor-pointer">
          {isSimple ? '授权查看当前白名单' : '提权刷新列表 (UAC)'}
        </button>
      </div>

      <div class="flex flex-wrap gap-2">
        <input
          bind:value={newExclPath}
          placeholder="粘贴文件夹完整路径，例如 D:\Projects 或 C:\Users\YourName\.cargo"
          class="min-w-64 flex-1 rounded-lg border border-border bg-surface px-3 py-1.5 font-mono text-[12px] text-ink outline-none focus:border-accent"
        />
        <button
          type="button"
          onclick={() => void pickDefenderFolder()}
          disabled={!!appStore.busyLabel}
          class="flex items-center gap-1.5 rounded-lg border border-border bg-panel-alt px-3 py-1.5 text-[12px] font-medium text-ink hover:border-accent cursor-pointer"
        >
          <FolderOpen size={14} /><span>浏览…</span>
        </button>
        <button type="button" onclick={() => void modifyDefenderExcl('add', newExclPath)} disabled={!!appStore.busyLabel} class="flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1.5 text-[12px] font-medium text-accent-ink cursor-pointer">
          <FolderPlus size={14} /><span>加入白名单</span>
        </button>
      </div>

      {#if recExcls.length > 0}
        <div class="rounded-lg border border-border bg-surface/50 p-3 space-y-2">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="text-[12px] font-medium text-ink">
              本机已检测到的常用编译 / 包缓存目录（一键加入白名单）
            </span>
            <span class="text-[10.5px] text-ink-subtle">仅展示当前电脑实际存在的目录；也可点「浏览…」添加代码工作区</span>
          </div>
          <div class="grid gap-2 sm:grid-cols-2">
            {#each recExcls as r (r.id)}
              <div class="flex items-center justify-between gap-2 rounded-lg border border-border bg-panel px-3 py-2 text-[11.5px]">
                <div class="min-w-0">
                  <div class="font-medium text-ink">{r.label}</div>
                  <div class="truncate font-mono text-[10.5px] text-ink-subtle" title={r.path}>{r.path}</div>
                  {#if !isSimple}
                    <div class="truncate text-[10px] text-ink-subtle">{r.desc}</div>
                  {/if}
                </div>
                {#if r.alreadyExcluded}
                  <span class="inline-flex shrink-0 items-center gap-1 rounded-full bg-ok/15 px-2 py-0.5 text-[10.5px] font-medium text-ok">
                    <Check size={11} /> 已排除
                  </span>
                {:else}
                  <button
                    type="button"
                    disabled={!!appStore.busyLabel}
                    onclick={() => void modifyDefenderExcl('add', r.path)}
                    class="shrink-0 rounded-md border border-accent/40 bg-accent-soft px-2.5 py-1 text-[11px] font-medium text-accent hover:bg-accent hover:text-white disabled:opacity-45 cursor-pointer"
                  >
                    + 加入
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      {/if}

      {#if secData.defender.exclusionPaths.length > 0}
        <div class="divide-y divide-border rounded-xl border border-border">
          {#each secData.defender.exclusionPaths as p (p)}
            <div class="flex items-center justify-between gap-3 px-4 py-2 text-[12px]">
              <span class="truncate font-mono text-ink">{p}</span>
              <button type="button" onclick={() => void modifyDefenderExcl('remove', p)} class="shrink-0 text-ink-subtle hover:text-danger cursor-pointer" title="移除"><Trash2 size={13} /></button>
            </div>
          {/each}
        </div>
      {:else if secData.defender.note}
        <div class="rounded-lg border border-border bg-surface/60 px-3.5 py-2.5 text-[12px] text-ink-subtle">
          {secData.defender.note}
        </div>
      {/if}
    </section>

    <div bind:this={certEl}>
      <CertBlockerPanel />
    </div>

    {#if isSimple}
      <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-dashed border-border bg-surface/50 px-4 py-3 text-[12px] text-ink-subtle">
        <span>已自动隐藏 UAC 底层注册表数值与组策略技术标记；不确定某项作用时保持「最推荐」即可。</span>
        <button type="button" onclick={() => void appStore.setUiMode('expert')} class="shrink-0 font-medium text-accent hover:underline cursor-pointer">
          需要时点此切换到专业模式 →
        </button>
      </div>
    {/if}
  {/if}
</div>
