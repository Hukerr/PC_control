<script lang="ts">
  import {
    AlertTriangle,
    CheckCircle2,
    ChevronDown,
    ChevronRight,
    ImageOff,
    Layers,
    Loader2,
    Play,
    RefreshCw,
    ShieldCheck,
    Wrench,
  } from 'lucide-svelte';
  import { api, formatApiError } from '../../lib/api';
  import { appStore } from '../../lib/stores/app.svelte';
  import type { SystemRepairResult } from '../../lib/types';

  let runningOp = $state<string | null>(null);
  let confirmOp = $state<string | null>(null);
  let lastResult = $state<SystemRepairResult | null>(null);
  let showRaw = $state(false);

  let isSimple = $derived(appStore.settings.uiMode === 'simple');

  interface RepairCard {
    op: string;
    group: 'quick' | 'system';
    title: string;
    simpleDesc: string;
    cmdHint: string;
    eta: string;
    badge: string;
    badgeCls: string;
    needsAdmin: boolean;
    confirmFirst?: boolean;
  }

  const cards: RepairCard[] = [
    {
      op: 'icon_cache_rebuild',
      group: 'quick',
      title: '重建图标与缩略图缓存',
      simpleDesc: '桌面快捷方式变成白纸、图片不显示缩略图时点这个。会瞬间重启一下桌面任务栏，几秒钟恢复。',
      cmdHint: '删除 IconCache.db / iconcache_*.db / thumbcache_*.db 并重启 explorer.exe',
      eta: '约 3 秒 · 免管理员',
      badge: '高频急救',
      badgeCls: 'bg-ok/15 text-ok',
      needsAdmin: false,
    },
    {
      op: 'dism_check',
      group: 'quick',
      title: '系统映像快速体检',
      simpleDesc: '只读检查 Windows 系统底层组件有没有损坏标记，不改动任何文件。',
      cmdHint: 'dism /Online /Cleanup-Image /CheckHealth',
      eta: '约 5 秒',
      badge: '只读',
      badgeCls: 'bg-accent-soft text-accent',
      needsAdmin: true,
    },
    {
      op: 'winsxs_analyze',
      group: 'quick',
      title: '分析 WinSxS 更新备份体积',
      simpleDesc: '看看 C:\\Windows\\WinSxS 占了多少空间，以及微软官方建不建议清理。',
      cmdHint: 'dism /Online /Cleanup-Image /AnalyzeComponentStore',
      eta: '约 20–60 秒',
      badge: '只读',
      badgeCls: 'bg-accent-soft text-accent',
      needsAdmin: true,
    },
    {
      op: 'sfc_scan',
      group: 'system',
      title: 'SFC 系统文件校验与修复',
      simpleDesc: '遇到系统报错、设置打不开、开始菜单失灵或蓝屏后，自动扫描并替换损坏的 Windows 系统文件。',
      cmdHint: 'sfc /scannow',
      eta: '约 2–6 分钟',
      badge: '经典修复',
      badgeCls: 'bg-accent-soft text-accent',
      needsAdmin: true,
    },
    {
      op: 'dism_scan',
      group: 'system',
      title: 'DISM 深度完整性扫描',
      simpleDesc: '比快速体检更彻底地逐一校验系统映像文件是否损坏（仅扫描不修改）。',
      cmdHint: 'dism /Online /Cleanup-Image /ScanHealth',
      eta: '约 2–5 分钟',
      badge: '只读',
      badgeCls: 'bg-surface text-ink-subtle ring-1 ring-border',
      needsAdmin: true,
    },
    {
      op: 'dism_restore',
      group: 'system',
      title: 'DISM 联网修复系统映像',
      simpleDesc: '如果 SFC 提示“发现损坏但无法修复”，先点这个从微软服务器拉取完好组件修复，再重跑 SFC。',
      cmdHint: 'dism /Online /Cleanup-Image /RestoreHealth',
      eta: '约 3–10 分钟（需联网）',
      badge: '深度修复',
      badgeCls: 'bg-warn/15 text-warn',
      needsAdmin: true,
      confirmFirst: true,
    },
    {
      op: 'winsxs_cleanup',
      group: 'system',
      title: '清理 WinSxS 旧版更新组件',
      simpleDesc: '安全清理已被新补丁取代的旧版 Windows 更新备份，通常可帮 C 盘释放 1–5 GB 空间。',
      cmdHint: 'dism /Online /Cleanup-Image /StartComponentCleanup',
      eta: '约 2–8 分钟',
      badge: '释放 C 盘',
      badgeCls: 'bg-ok/15 text-ok',
      needsAdmin: true,
      confirmFirst: true,
    },
    {
      op: 'wu_reset',
      group: 'system',
      title: '重置 Windows 更新组件缓存',
      simpleDesc: 'Windows 更新一直卡在 0%/100% 或反复报错时使用：重启更新服务并清空损坏的下载队列。',
      cmdHint: 'net stop wuauserv/bits/cryptsvc → 清空 Download & catroot2 → 重启服务',
      eta: '约 15 秒',
      badge: '高阶急救',
      badgeCls: 'bg-danger/15 text-danger',
      needsAdmin: true,
      confirmFirst: true,
    },
  ];

  async function runRepair(card: RepairCard) {
    if (!appStore.inTauri || runningOp) return;
    if (card.confirmFirst && confirmOp !== card.op) {
      confirmOp = card.op;
      return;
    }
    confirmOp = null;
    runningOp = card.op;
    appStore.busyLabel = `正在执行「${card.title}」（${card.eta}）…`;
    try {
      const res = await api.executeAction('system.repair.run', { op: card.op });
      const data = res.after as Partial<SystemRepairResult> | undefined;
      if (data && typeof data.summary === 'string') {
        lastResult = {
          op: data.op ?? card.op,
          label: data.label ?? card.title,
          exitCode: data.exitCode ?? 0,
          elapsedSecs: data.elapsedSecs ?? 0,
          summary: data.summary,
          output: data.output ?? '',
          rebootRecommended: Boolean(data.rebootRecommended),
        };
        showRaw = !isSimple;
      }
      await Promise.all([appStore.refreshElevation(), appStore.refreshAudits()]);
      appStore.pushToast('ok', res.message);
    } catch (err) {
      appStore.pushToast('error', formatApiError(err));
    } finally {
      runningOp = null;
      appStore.busyLabel = null;
    }
  }
</script>

<div class="space-y-4">
  <section class="rounded-xl border border-border bg-panel p-5">
    <div class="flex items-start gap-3">
      <Wrench class="mt-0.5 h-5 w-5 shrink-0 text-accent" />
      <div class="space-y-1">
        <h3 class="text-[15px] font-semibold text-ink">
          {isSimple ? 'Windows 系统急救与健康修复' : '系统健康与组件修复 · DISM / SFC / WinSxS'}
        </h3>
        <p class="text-[12.5px] text-ink-subtle">
          {#if isSimple}
            全部调用微软官方自带修复命令，不装第三方驱动、不改个人文件。遇到系统卡顿报错时，推荐顺序：先「快速体检」→「SFC 校验修复」→ 若无法修复再点「DISM 联网修复」。
          {:else}
            受控白名单执行 `dism.exe`、`sfc.exe`（自动解码 UTF-16LE 输出）、Explorer 图标库重建与 WU 缓存重置，每次执行均记入 SQLite 审计日志。
          {/if}
        </p>
      </div>
    </div>
  </section>

  {#if lastResult}
    <section class="rounded-xl border {lastResult.exitCode === 0 || lastResult.exitCode === 3010 ? 'border-ok/40 bg-ok/5' : 'border-warn/40 bg-warn/5'} p-4">
      <div class="flex flex-wrap items-start justify-between gap-2">
        <div class="flex items-start gap-2.5">
          {#if lastResult.exitCode === 0 || lastResult.exitCode === 3010}
            <CheckCircle2 class="mt-0.5 h-4.5 w-4.5 shrink-0 text-ok" />
          {:else}
            <AlertTriangle class="mt-0.5 h-4.5 w-4.5 shrink-0 text-warn" />
          {/if}
          <div>
            <div class="text-[13.5px] font-semibold text-ink">
              {lastResult.label}
              <span class="ml-1.5 font-mono text-[11px] font-normal text-ink-subtle">
                耗时 {lastResult.elapsedSecs}s · 返回码 {lastResult.exitCode}
              </span>
            </div>
            <p class="mt-0.5 text-[12.5px] text-ink">{lastResult.summary}</p>
            {#if lastResult.rebootRecommended}
              <p class="mt-1 text-[11.5px] font-medium text-warn">
                建议稍后重启电脑，让修复后的系统组件完全生效。
              </p>
            {/if}
          </div>
        </div>
        {#if lastResult.output}
          <button
            type="button"
            onclick={() => (showRaw = !showRaw)}
            class="inline-flex items-center gap-1 rounded-md border border-border bg-panel px-2.5 py-1 text-[11.5px] text-ink-subtle hover:text-ink"
          >
            {#if showRaw}<ChevronDown class="h-3.5 w-3.5" />{:else}<ChevronRight class="h-3.5 w-3.5" />{/if}
            <span>{showRaw ? '收起原始输出' : '展开原始输出'}</span>
          </button>
        {/if}
      </div>
      {#if showRaw && lastResult.output}
        <pre class="mt-3 max-h-64 overflow-auto rounded-lg border border-border bg-surface p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-ink">{lastResult.output}</pre>
      {/if}
    </section>
  {/if}

  <div class="grid gap-3 md:grid-cols-2">
    {#each cards as card (card.op)}
      <div class="flex flex-col justify-between gap-3 rounded-xl border border-border bg-panel p-4">
        <div class="space-y-1.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              {#if card.op === 'icon_cache_rebuild'}
                <ImageOff class="h-4 w-4 text-ok" />
              {:else if card.op.startsWith('winsxs')}
                <Layers class="h-4 w-4 text-accent" />
              {:else if card.op === 'wu_reset'}
                <RefreshCw class="h-4 w-4 text-danger" />
              {:else}
                <ShieldCheck class="h-4 w-4 text-accent" />
              {/if}
              <h4 class="text-[13.5px] font-semibold text-ink">{card.title}</h4>
            </div>
            <span class="rounded-full px-2 py-0.5 text-[10.5px] font-medium {card.badgeCls}">
              {card.badge}
            </span>
          </div>
          <p class="text-[12px] leading-relaxed text-ink-subtle">{card.simpleDesc}</p>
          {#if !isSimple}
            <div class="rounded-md bg-surface px-2.5 py-1 font-mono text-[10.5px] text-ink-subtle">
              {card.cmdHint}
            </div>
          {/if}
        </div>

        <div class="flex items-center justify-between gap-2 border-t border-border/70 pt-2.5">
          <span class="text-[11px] text-ink-subtle">
            {card.eta}{#if card.needsAdmin} · 需管理员{/if}
          </span>
          <div class="flex items-center gap-1.5">
            {#if confirmOp === card.op}
              <button
                type="button"
                onclick={() => (confirmOp = null)}
                class="rounded-md border border-border px-2.5 py-1 text-[11.5px] text-ink-subtle hover:text-ink"
              >
                取消
              </button>
              <button
                type="button"
                onclick={() => runRepair(card)}
                class="inline-flex items-center gap-1 rounded-md bg-warn px-3 py-1 text-[11.5px] font-medium text-white hover:brightness-110"
              >
                确认执行
              </button>
            {:else}
              <button
                type="button"
                onclick={() => runRepair(card)}
                disabled={!!runningOp || !appStore.inTauri}
                class="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-[12px] font-medium text-ink transition hover:border-accent/60 hover:text-accent disabled:opacity-50"
              >
                {#if runningOp === card.op}
                  <Loader2 class="h-3.5 w-3.5 animate-spin" />
                  <span>执行中…</span>
                {:else}
                  <Play class="h-3.5 w-3.5" />
                  <span>立即运行</span>
                {/if}
              </button>
            {/if}
          </div>
        </div>
      </div>
    {/each}
  </div>
</div>
