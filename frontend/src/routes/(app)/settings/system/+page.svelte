<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { downloadAdminLogs } from '$lib/api/audit';
import { getKillSwitchStatus, toggleKillSwitch } from '$lib/api/admin';
  import type { KillSwitchStatus } from '$lib/api/admin';
  import { getSmtpConfig, updateSmtpConfig, testSmtp, type SmtpConfigView, type SmtpConfigInput } from '$lib/api/email';
import { me } from '$lib/api/auth';
  import type { MeResponse } from '$lib/api/types';
  import { onMount } from 'svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import GuideTip from '$lib/components/GuideTip.svelte';

let user = $state<MeResponse | null>(null);
  let loading = $state(true);
  let exporting = $state(false);

  // 顶部 tab 切换：安全控制台 / 邮件服务
  type SysTab = 'security' | 'email';
  // 支持 ?tab=email 直达邮件服务（通知页「去开启」引导跳转用）。
  const initialTabParam = page.url.searchParams.get('tab');
  const initialTab: SysTab = initialTabParam === 'email' ? 'email' : 'security';
  let tab = $state<SysTab>(initialTab);
  const sysTabs: { value: SysTab; label: string }[] = [
    { value: 'security', label: '安全控制台' },
    { value: 'email', label: '邮件服务' },
  ];

  // —— SMTP 配置引导（docs/19）：用右下角 GuideTip 轻引导，不逐字段遮罩。
  // ① 未配置时进入 email tab → 右下角提示"在此配置 SMTP"（可关闭，不锁交互）
  // ② 保存成功后 → 右下角提示"邮件服务已启用，去个人设置开启开关"（点按钮才跳，不自动跳）
  const smtpTipWanted = $derived(page.url.searchParams.get('guide') === 'smtp' || page.url.searchParams.get('tab') === 'email');
  let smtpTipOpen = $state(false);
  let smtpTipConsumed = $state(false); // 未配置提示只弹一次
  let smtpSavedTipOpen = $state(false); // 保存成功后的提示

  function dismissSmtpTip() { smtpTipOpen = false; smtpTipConsumed = true; }
  function goToProfileNotify() { smtpSavedTipOpen = false; void goto('/settings/profile?tab=email-notify'); }

  let ksStatus = $state<KillSwitchStatus | null>(null);
  let ksLoading = $state(false);
  let ksToggling = $state(false);
  let ksReason = $state('');
  let ksConfirmOpen = $state(false);

  // —— SMTP 配置（docs/19 邮件通知）。
  // 无「启用」开关：配置了 SMTP 即启用，没配就是不启用。
  // 无「TLS」开关：加密由端口决定（465=SMTPS / 587=STARTTLS / 其他=明文）。
  let smtp = $state<SmtpConfigView | null>(null);
  let smtpForm = $state({ host: '', port: 587, username: '', password: '', from: '', from_name: '' });
  let smtpLoading = $state(true);
  let smtpSaving = $state(false);
  let smtpTesting = $state(false);
  let smtpTestEmail = $state('');
  // 「显示密码」切换：默认输入框展示掩码（已设置时），点「显示」填入明文，点「隐藏」恢复掩码。
  let showPwd = $state(false);
  const PWD_MASK = '••••••';

  function toggleShowPwd() {
    if (showPwd) {
      // 隐藏：恢复掩码，回到「掩码 = 保留原值」语义
      showPwd = false;
      if (smtp?.password) smtpForm.password = PWD_MASK;
      else smtpForm.password = '';
    } else {
      // 显示：从刚读回来的配置里取明文填入
      if (smtp?.password) smtpForm.password = smtp.password;
      showPwd = true;
    }
  }

  const PORT_OPTIONS = [
    { value: '25', label: '25（明文）' },
    { value: '465', label: '465（SMTPS 加密）' },
    { value: '587', label: '587（STARTTLS 加密）' },
  ];
  const portOptionLabel = (p: number) => PORT_OPTIONS.find((o) => o.value === String(p))?.label ?? `${p}（明文）`;

  const smtpConfigured = $derived(Boolean(smtp?.host.trim()));

  onMount(async () => {
    try { user = (await me()).data; }
    catch (e) { toastErr(e, '系统信息加载失败'); }
    finally { loading = false; }
    if (user?.system_role === 'super_admin') {
      await loadKillSwitch();
      await loadSmtp();
    }
  });

  // 引导联动：进入 email tab 且未配置 SMTP → 右下角提示"在此配置"（只弹一次，不遮罩）
  $effect(() => {
    if (smtpTipWanted && tab === 'email' && !smtpLoading && smtp && !smtpConfigured && !smtpTipConsumed) {
      smtpTipOpen = true;
    } else if (smtpConfigured) {
      smtpTipOpen = false; // 已配置就不再弹"未配置"提示
    }
  });

  async function loadSmtp() {
    smtpLoading = true;
    try {
      smtp = (await getSmtpConfig()).data;
      smtpForm = {
        host: smtp.host,
        port: smtp.port ?? 587,
        username: smtp.username ?? '',
        // 已设置的密码用掩码占位展示；未设置则留空
        password: smtp.password ? PWD_MASK : '',
        from: smtp.from,
        from_name: smtp.from_name ?? '',
      };
    } catch (e) {
      toastErr(e, 'SMTP 配置加载失败');
    } finally {
      smtpLoading = false;
    }
  }

  async function saveSmtp() {
    if (!smtpForm.host.trim()) { toast.error('请填写 SMTP 主机'); return; }
    if (!smtpForm.from.trim()) { toast.error('请填写发件人地址'); return; }
    smtpSaving = true;
    const input: SmtpConfigInput = {
      enabled: true, // 配置即启用
      host: smtpForm.host.trim(),
      port: smtpForm.port || null,
      username: smtpForm.username.trim() || null,
      password: smtpForm.password || null, // 空 = 保留原密码（后端处理）
      from: smtpForm.from.trim(),
      from_name: smtpForm.from_name.trim() || null,
      tls: null, // 加密由端口决定，无需用户选择
    };
    try {
      const res = (await updateSmtpConfig(input)).data;
      smtp = res;
      smtpForm.password = '';
      toast.success('SMTP 配置已保存');
      await loadSmtp(); // 刷新 has_password 等掩码状态
      smtpTipOpen = false;
      smtpSavedTipOpen = true; // 保存成功 → 右下角提示去个人设置开开关
    } catch (e) {
      toastErr(e, '保存失败');
    } finally {
      smtpSaving = false;
    }
  }

  async function sendTest() {
    if (!smtpTestEmail.trim()) { toast.error('请填写测试收件邮箱'); return; }
    smtpTesting = true;
    try {
      await testSmtp(smtpTestEmail.trim());
      toast.success('测试邮件已发送，请查收');
    } catch (e) {
      toastErr(e, '测试发送失败');
    } finally {
      smtpTesting = false;
    }
  }

 async function exportLogs() {
   exporting = true;
   try {
     const blob = await downloadAdminLogs();
     const url = URL.createObjectURL(blob);
     const a = document.createElement('a');
     a.href = url;
     a.download = 'admin-operation-logs.csv';
     a.click();
     URL.revokeObjectURL(url);
   } catch (e) { toastErr(e, '全局日志导出失败'); }
   finally { exporting = false; }
 }

 async function loadKillSwitch() {
   ksLoading = true;
   try { ksStatus = (await getKillSwitchStatus()).data; }
   catch (e) { toastErr(e, '紧急切断状态加载失败'); }
   finally { ksLoading = false; }
 }

 function openToggle() {
   ksReason = '';
   ksConfirmOpen = true;
 }

 async function confirmToggle() {
   if (!ksStatus) return;
   ksToggling = true;
   try {
     const next = !ksStatus.active;
     const result = (await toggleKillSwitch({ active: next, reason: ksReason || undefined })).data;
     ksStatus = result;
     ksConfirmOpen = false;
     toast.success(next ? '紧急切断已激活 — 所有写操作已暂停' : '紧急切断已关闭 — 系统恢复正常');
   } catch (e) { toastErr(e, '操作失败'); }
   finally { ksToggling = false; }
 }

 function formatDateTime(iso: string | null): string {
   if (!iso) return '—';
   return new Date(iso).toLocaleString('zh-CN');
 }
</script>

<PageHeader title="系统管理">
  {#snippet actions()}
    <button class="btn btn-secondary btn-sm" onclick={exportLogs} disabled={exporting}>{exporting ? '导出中…' : '导出全局日志'}</button>
  {/snippet}
</PageHeader>

<div class="sys-tabs">
  {#if user?.system_role === 'super_admin'}
    <div class="segmented" role="tablist" aria-label="系统管理功能切换">
      {#each sysTabs as t (t.value)}
        <button type="button" role="tab" class:active={tab === t.value} aria-selected={tab === t.value} onclick={() => (tab = t.value)}>{t.label}</button>
      {/each}
    </div>
  {/if}
</div>

{#if loading}
  <LoadingState label="正在加载系统信息…" />
{:else if !user}
  <p class="muted">无法加载用户信息。</p>
{:else if user?.system_role !== 'super_admin'}
  <p class="muted">系统管理仅超管可访问。</p>
{:else if tab === 'security'}
  <section class="workspace-card ks-card {ksStatus?.active ? 'active' : 'idle'}">
    {#if ksLoading}
      <p class="muted">加载中…</p>
    {:else if ksStatus}
      <div class="ks-left">
        <div class="ks-indicator"></div>
        <div>
          <div class="ks-label">紧急切断开关</div>
          <div class="ks-state">{ksStatus.active ? '已激活 · 所有写操作已暂停' : '正常 · 系统运行中'}</div>
          {#if ksStatus.active}
            <div class="ks-detail">
              {#if ksStatus.reason}<div><span class="muted">原因：</span>{ksStatus.reason}</div>{/if}
              <div><span class="muted">激活时间：</span>{formatDateTime(ksStatus.at)}</div>
            </div>
          {/if}
        </div>
      </div>
      <div class="ks-right">
        {#if ksStatus.active}
          <button class="btn btn-primary btn-sm" onclick={openToggle}>关闭紧急切断</button>
        {:else}
          <button class="btn btn-danger btn-sm" onclick={openToggle}>激活紧急切断</button>
        {/if}
      </div>
    {/if}
  </section>
  <p class="hint">写操作暂停，读不受影响。</p>

{:else if tab === 'email'}
  {#if smtpLoading}
    <LoadingState label="正在加载邮件配置…" />
  {:else if smtp}
    <section class="workspace-card" data-tour="smtp-form">
      <div class="smtp-status">
        <span class="badge {smtpConfigured ? 'ok' : 'none'}" title={smtpConfigured ? '' : '配置 SMTP 后，用户可在个人设置里开启邮件通知（站内通知外发）'}>{smtpConfigured ? '已启用' : '未配置'}</span>
        {#if smtpConfigured}
          <span class="smtp-status-text">当前主机 {smtp.host}：{portOptionLabel(smtp.port ?? 587)}</span>
        {/if}
      </div>
      <div class="form-grid">
        <label data-tour="smtp-host">
          <span>SMTP 主机</span>
          <input class="field" bind:value={smtpForm.host} placeholder="smtp.example.com" />
        </label>
        <label data-tour="smtp-port">
          <span>端口</span>
          <Dropdown class="boxed" value={String(smtpForm.port)} options={PORT_OPTIONS} placeholder="选择端口" ariaLabel="SMTP 端口" onselect={(v) => (smtpForm.port = Number(v))} />
        </label>
        <label data-tour="smtp-auth">
          <span>用户名</span>
          <input class="field" bind:value={smtpForm.username} placeholder="可选" />
        </label>
<label>
  <span>密码</span>
  <div class="pwd-box">
    <input class="field pwd-input" type={showPwd ? 'text' : 'password'} bind:value={smtpForm.password} placeholder={smtpConfigured ? '••••••' : '可选'} autocomplete="new-password" />
    {#if smtp.has_password}
      <button type="button" class="pwd-eye" title={showPwd ? '隐藏密码' : '显示密码'} aria-label={showPwd ? '隐藏密码' : '显示密码'} onclick={toggleShowPwd}>
        <Icon name={showPwd ? 'eye-off' : 'eye'} size={16} />
      </button>
    {/if}
  </div>
</label>
        <label data-tour="smtp-from">
          <span>发件人地址</span>
          <input class="field" bind:value={smtpForm.from} placeholder="noreply@example.com" />
        </label>
        <label>
          <span>发件人名称</span>
          <input class="field" bind:value={smtpForm.from_name} placeholder="朴捷 Projecty" />
        </label>
      </div>
      <div class="smtp-actions" data-tour="smtp-save">
        <div class="test-line">
          <input class="field" bind:value={smtpTestEmail} placeholder="test@example.com" aria-label="测试收件邮箱" />
          <button class="btn btn-secondary btn-sm" onclick={sendTest} disabled={smtpTesting}>{smtpTesting ? '发送中…' : '测试连接'}</button>
        </div>
        <button class="btn btn-primary btn-sm" onclick={saveSmtp} disabled={smtpSaving}>{smtpSaving ? '保存中…' : '保存配置'}</button>
      </div>
    </section>
  {/if}
{/if}

<!-- 紧急切断操作确认 -->
<Modal open={ksConfirmOpen && !!ksStatus} title={ksStatus?.active ? '关闭紧急切断' : '激活紧急切断'} onClose={() => (ksConfirmOpen = false)}>
  {#if ksStatus && !ksStatus.active}
    <p class="warning"><Icon name="alert" size={14} /> 激活后 <strong>所有写操作会立即被暂停</strong>，所有 Agent 调用将收到 503 错误。</p>
    <label>
      <span class="field-label">激活原因（必填）</span>
      <textarea class="field" bind:value={ksReason} rows={3} placeholder="为什么要激活？例如：API Key 泄漏 / Agent 执行异常"></textarea>
    </label>
  {:else if ksStatus}
    <p>确定要关闭紧急切断吗？关闭后写操作将恢复正常。</p>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (ksConfirmOpen = false)} disabled={ksToggling}>取消</button>
    <button
      class={ksStatus?.active ? 'btn btn-primary' : 'btn btn-secondary danger'}
      type="button"
      onclick={confirmToggle}
      disabled={ksToggling || (ksStatus && !ksStatus.active && !ksReason.trim())}
    >
      {ksToggling ? '处理中…' : (ksStatus?.active ? '确认关闭' : '确认激活')}
    </button>
  {/snippet}
</Modal>

<!-- SMTP 引导：右下角轻提示。未配置时提示如何配；保存成功后引导去个人设置开开关 -->
<GuideTip
  open={smtpTipOpen}
  title="配置邮件服务"
  description="填好 SMTP 主机、端口与发件人，保存后即可邮件外发通知。"
  onClose={dismissSmtpTip}
/>
<GuideTip
  open={smtpSavedTipOpen}
  title="邮件服务已启用"
  description="去个人设置绑定邮箱并打开「邮件通知」即可收邮件。"
  actionLabel="去个人设置"
  onAction={goToProfileNotify}
  onClose={() => (smtpSavedTipOpen = false)}
/>

<style>
  /* 顶部 tab 切换与授权横幅同一视觉：靠左，下方留出内容间隔 */
  .sys-tabs { display: flex; align-items: center; margin-bottom: 16px; }

  .ks-card { display: flex; align-items: center; justify-content: space-between; gap: 16px; }
  .ks-card.active {
    background: color-mix(in srgb, var(--color-danger) 6%, var(--color-surface));
    border-color: color-mix(in srgb, var(--color-danger) 40%, transparent);
  }
  .ks-left { display: flex; align-items: center; gap: 14px; }
  .ks-indicator {
    width: 12px; height: 12px; border-radius: 50%;
    background: var(--color-success);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-success) 20%, transparent);
  }
  .ks-card.active .ks-indicator {
    background: var(--color-danger);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-danger) 20%, transparent);
    animation: pulse 1.5s ease-in-out infinite;
  }
  @keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.5; } }
  .ks-label { font-size: 12px; color: var(--color-text-muted); font-weight: 500; }
  .ks-state { font-size: 14px; font-weight: 600; }
  .ks-detail { font-size: 12px; color: var(--color-text-muted); margin-top: 4px; display: flex; flex-direction: column; gap: 2px; }

  .hint { color: var(--color-text-muted); font-size: 12px; margin: 6px 0 0; }
  .warning { color: var(--color-danger); font-weight: 500; margin: 0 0 12px; }
  .warning :global(svg) { vertical-align: -2px; margin-right: 4px; }
  .field { width: 100%; }

  /* 紧急切断确认弹窗：激活原因标签 + 文本域（.field 只挂文本域，标签用 .field-label） */
  .field-label { display: block; margin-bottom: 6px; color: var(--color-text-secondary); font-size: 13px; font-weight: 500; }

  /* SMTP 配置卡：状态行 + form-grid（与其他表单同款两列字段） + 底部操作 */
  .smtp-status { display: flex; align-items: center; gap: 10px; margin-bottom: 16px; }
  .smtp-status .badge { flex: none; font-size: 12px; padding: 2px 10px; border-radius: 999px; font-weight: 500; }
  .smtp-status .badge.ok { background: color-mix(in srgb, var(--color-success) 16%, transparent); color: var(--color-success); }
  .smtp-status .badge.none { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .smtp-status-text { font-size: 13px; color: var(--color-text-muted); }
  .smtp-actions { display: flex; align-items: center; gap: 12px; margin-top: 18px; }
  .smtp-actions .test-line { display: flex; gap: 8px; flex: 1; max-width: 380px; }

  /* 密码框：眼睛图标悬停在输入框内部右侧，透明无边框纯 icon */
  .pwd-box { position: relative; }
  .pwd-input { padding-right: 34px; }
  .pwd-eye {
    position: absolute; top: 50%; transform: translateY(-50%);
    right: 8px; display: inline-flex; align-items: center; justify-content: center;
    padding: 0; border: 0; background: transparent; line-height: 0;
    color: var(--color-text-muted); cursor: pointer;
    transition: color var(--transition-fast);
  }
  .pwd-eye:hover { color: var(--color-text); }
</style>
