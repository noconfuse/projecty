<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import Modal from '$lib/components/Modal.svelte';
  import { me, updateProfile, changePassword, resetOnboarding } from '$lib/api/auth';
  import { getMyNotificationSettings, updateMyNotificationSettings } from '$lib/api/email';
  import { listMineDepartments } from '$lib/api/departments';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { session } from '$lib/features/auth/session.svelte';
  import type { DepartmentView, MeResponse } from '$lib/api/types';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import Tour, { type TourStep } from '$lib/components/Tour.svelte';

  let user = $state<MeResponse | null>(null);
  let loading = $state(true);
  /** 当前账号直接所属的部门（可能多个；来自 /departments/mine） */
  let departments = $state<DepartmentView[]>([]);
  let editOpen = $state(false);
  let editName = $state('');
  let editEmail = $state('');
  let saving = $state(false);
  let resetOpen = $state(false);
  let currentPassword = $state('');
  let newPassword = $state('');
  let confirmPassword = $state('');
  let resetSaving = $state(false);
  let resetDone = $state(false);

  // —— 邮件通知偏好（docs/19：邮件 = 站内通知外发，范围与站内通知一致，单一开关） ——
  let emailNotifyEnabled = $state(false);
  let smtpConfigured = $state(false);
  let notifySaving = $state(false);

  // 邮箱/开关引导（?tab=email-notify 进入时，用镂空遮罩引导绑定邮箱 + 打开开关）
  // ⚠️ emailGuideConsumed：完成/跳过置位，防止 $effect 因 URL 参数仍在而反复把引导弹回来。
  const emailGuideWanted = $derived(page.url.searchParams.get('tab') === 'email-notify');
  let emailGuideOpen = $state(false);
  let emailGuideConsumed = $state(false);
  const emailTourSteps = $derived<TourStep[]>([
    { selector: '[data-tour="email-row"]', title: '1. 绑定邮箱', body: user?.email ? `当前邮箱：${user.email}。如需修改点右上角「编辑资料」。` : '当前未设置邮箱，点右上角「编辑资料」填写邮箱。', placement: 'bottom' },
    // 有邮箱 → 高亮开关让它打开；没邮箱 → 开关未渲染（{#if user.email}），只好高亮「编辑资料」按钮
    user?.email
      ? { selector: '[data-tour="email-switch"]', title: '2. 开启邮件通知', body: '打开开关后，你收到的站内通知（范围一致）会同步发邮件到该邮箱。', placement: 'bottom' }
      : { selector: '[data-tour="edit-profile"]', title: '2. 填写邮箱', body: '打开「编辑资料」填写邮箱并保存，之后邮件通知开关就会出现在邮箱旁边。', placement: 'bottom' },
  ]);
  // 完成/跳过：关闭引导并移除 URL 参数，避免下次进来还带 ?tab=email-notify
  function finishEmailGuide() {
    emailGuideOpen = false;
    emailGuideConsumed = true;
    void goto('/settings/profile', { replaceState: true });
  }

  async function saveEmailNotifications(next: boolean) {
    notifySaving = true;
    // 受控开关：先乐观更新本地状态（onchange 已把新值传进来），再提交
    emailNotifyEnabled = next;
    try {
      const res = (await updateMyNotificationSettings(next)).data;
      emailNotifyEnabled = res.email_notify_enabled;
      smtpConfigured = res.smtp_configured;
      toast.success(res.email_notify_enabled ? '邮件通知已开启' : '邮件通知已关闭');
    } catch (error) {
      toastErr(error, '保存失败');
    } finally {
      notifySaving = false;
    }
  }

  const roleLabel = (value: string) => (value === 'super_admin' ? '超级管理员' : '普通用户');

  onMount(async () => {
    try {
      user = (await me()).data;
    } catch (error) {
      toastErr(error, '资料加载失败');
    } finally {
      loading = false;
    }
    try {
      const settings = (await getMyNotificationSettings()).data;
      emailNotifyEnabled = settings.email_notify_enabled;
      smtpConfigured = settings.smtp_configured;
    } catch {
      /* 邮件偏好读取失败不阻塞页面 */
    }
    try {
      departments = (await listMineDepartments()).data.items;
    } catch {
      /* 所属部门读取失败不阻塞页面 */
    }
  });

  // 引导联动：?tab=email-notify 进入 → 资料加载完成即打开镂空遮罩引导；
  // 只要还没消费过（防 URL 参数残留导致死循环重弹）
  $effect(() => {
    if (emailGuideWanted && !loading && user && !emailGuideConsumed && !emailGuideOpen) {
      emailGuideOpen = true;
    }
  });

  function openEdit() {
    editName = user?.display_name ?? '';
    editEmail = user?.email ?? '';
    editOpen = true;
  }

  async function saveEdit(event: SubmitEvent) {
    event.preventDefault();
    if (!editName.trim()) {
      toast.error('姓名不能为空');
      return;
    }
    saving = true;
    try {
      user = (await updateProfile(editName.trim(), editEmail.trim() || null)).data;
      meStore.set(user);
      editOpen = false;
    } catch (error) {
      toastErr(error, '保存失败');
    } finally {
      saving = false;
    }
  }

  function openReset() {
    currentPassword = '';
    newPassword = '';
    confirmPassword = '';
    resetDone = false;
    resetOpen = true;
  }

  // 重新播放引导:清空服务端进度(清单/各页导览),回到工作台即可重看
  let replaying = $state(false);
  async function replayOnboarding() {
    replaying = true;
    try {
      const updated = (await resetOnboarding()).data;
      meStore.set(updated);
      user = updated;
      toast.success('引导进度已重置，回到工作台将重新播放');
    } catch (error) {
      toastErr(error, '重置失败');
    } finally {
      replaying = false;
    }
  }

  async function saveReset(event: SubmitEvent) {
    event.preventDefault();
    if (newPassword !== confirmPassword) {
      toast.error('两次输入的新密码不一致');
      return;
    }
    if (newPassword.length < 8) {
      toast.error('新密码至少需要 8 个字符');
      return;
    }
    resetSaving = true;
    try {
      await changePassword(currentPassword, newPassword);
      resetDone = true;
      session.clear();
      setTimeout(() => goto('/login'), 800);
    } catch (error) {
      toastErr(error, '密码修改失败');
    } finally {
      resetSaving = false;
    }
  }
</script>

<PageHeader title="个人设置" />

{#if loading}
  <LoadingState label="正在加载个人资料…" />
{:else if user}
  <section class="workspace-card profile-card">
    <div class="profile">
      <div class="profile-avatar">{user.display_name.slice(0, 1)}</div>
      <div class="profile-main">
        <dl class="kv-list">
          <div><dt>显示名称</dt><dd>{user.display_name}</dd></div>
          <div><dt>账号</dt><dd>{user.account}</dd></div>
          <div class="email-row" data-tour="email-row">
            <dt>邮箱</dt>
            <dd class="email-cell">
              <span class="email-text">{user.email || '未设置'}</span>
            </dd>
          </div>
          {#if user.email}
            <div class="email-row notify-row" data-tour="email-switch">
              <dt>邮件通知</dt>
              <dd class="email-cell">
                <label
                  class="switch"
                  title={smtpConfigured ? '接收邮件通知（范围与站内通知一致）' : '管理员尚未配置邮件服务'}
                >
                  <input
                    type="checkbox"
                    checked={emailNotifyEnabled}
                    disabled={notifySaving || !smtpConfigured}
                    onchange={(e) => saveEmailNotifications((e.currentTarget as HTMLInputElement).checked)}
                  />
                  <span class="slider"></span>
                </label>
                {#if !smtpConfigured}
                  <span class="email-note">管理员尚未配置邮件服务</span>
                {/if}
              </dd>
            </div>
          {/if}
          <div>
            <dt>所属部门</dt>
            <dd class="dept-cell">
              {#if departments.length}
                {#each departments as dept, i (dept.id)}
                  {#if i > 0}<span class="dept-sep">、</span>{/if}
                  <a class="dept-link" href={`/departments/${dept.id}`}>{dept.path_names.join(' / ')}</a>
                {/each}
              {:else}
                未设置
              {/if}
            </dd>
          </div>
          <div><dt>系统角色</dt><dd>{roleLabel(user.system_role)}</dd></div>
          <div><dt>用户 ID</dt><dd><code>{user.id}</code></dd></div>
        </dl>
        <div class="profile-actions">
          <button type="button" class="btn btn-secondary btn-sm" onclick={openReset}>
            <Icon name="key" size={14} /> 重置密码
          </button>
          <button type="button" class="btn btn-secondary btn-sm" onclick={() => void replayOnboarding()} disabled={replaying}>
            <Icon name="rotate-ccw" size={14} /> {replaying ? '重置中…' : '重新播放引导'}
          </button>
          <button type="button" class="btn btn-primary btn-sm" data-tour="edit-profile" onclick={openEdit}>
            <Icon name="pencil" size={14} /> 编辑资料
          </button>
        </div>
      </div>
    </div>
  </section>
{/if}

<Modal open={editOpen} title="编辑个人资料" onClose={() => (editOpen = false)}>
  <form id="profile-edit-form" class="form-stack" onsubmit={saveEdit}>
    <label>
      <span>显示名称</span>
      <input bind:value={editName} placeholder="姓名(不超过 80 个字符)" />
    </label>
    <label>
      <span>邮箱</span>
      <input bind:value={editEmail} type="email" placeholder="name@example.com(可选)" />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (editOpen = false)}>取消</button>
    <button class="btn btn-primary" type="submit" form="profile-edit-form" disabled={saving}>
      {saving ? '保存中…' : '保存'}
    </button>
  {/snippet}
</Modal>

<Modal open={resetOpen} title="重置密码" onClose={() => (resetOpen = false)}>
  {#if resetDone}
    <p class="success-message">密码已修改，正在前往登录页…</p>
  {:else}
    <form id="password-reset-form" class="form-stack" onsubmit={saveReset}>
      <label>
        <span>当前密码</span>
        <input bind:value={currentPassword} type="password" autocomplete="current-password" />
      </label>
      <label>
        <span>新密码</span>
        <input bind:value={newPassword} type="password" autocomplete="new-password" placeholder="至少 8 个字符" />
      </label>
      <label>
        <span>确认新密码</span>
        <input bind:value={confirmPassword} type="password" autocomplete="new-password" />
      </label>
      <small class="hint">重置成功后所有登录会话都会失效，需要使用新密码重新登录。</small>
    </form>
  {/if}
  {#snippet footer()}
    {#if !resetDone}
      <button class="btn btn-secondary" type="button" onclick={() => (resetOpen = false)}>取消</button>
      <button class="btn btn-primary" type="submit" form="password-reset-form" disabled={resetSaving}>
        {resetSaving ? '提交中…' : '确认重置'}
      </button>
    {/if}
  {/snippet}
</Modal>

<!-- 邮件通知引导：镂空遮罩。完成/跳过即关闭（不跳走，用户就地操作开关） -->
<Tour steps={emailTourSteps} visible={emailGuideOpen} onFinish={finishEmailGuide} />

<style>
  .profile-card { display: grid; gap: 14px; }
  .profile { display: flex; align-items: start; gap: 20px; }
  .profile-avatar { display: grid; place-items: center; flex: 0 0 76px; height: 76px; border: 1px solid var(--color-border); border-radius: var(--radius-md); color: var(--color-text-secondary); background: var(--color-hover); font-size: 26px; font-weight: 600; }
  .profile-main { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 16px; }
  .kv-list { min-width: min(100%, 600px); }
  .profile-actions { display: flex; gap: 8px; }
  .success-message { margin: 0; color: var(--color-success); }
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
  .hint { color: var(--color-text-muted); }

  /* 邮箱行：邮箱 / 邮件通知 两行（开关独立成行，仅在已绑邮箱时显示） */
  .email-row { align-items: center; }
  .email-cell { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
  .email-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .email-note { font-size: 12px; color: var(--color-text-muted); }

  /* 所属部门：每个部门是一个可点链接，多个部门用「、」分隔并支持换行 */
  .dept-cell { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px; }
  .dept-link { color: var(--color-primary); cursor: pointer; }
  .dept-link:hover { text-decoration: underline; }
  .dept-sep { color: var(--color-text-muted); }

  /* switch 控件：隐藏 checkbox，画滑块 */
  .switch { position: relative; display: inline-block; width: 36px; height: 20px; flex: none; cursor: pointer; }
  .switch input { position: absolute; opacity: 0; width: 0; height: 0; }
  .switch .slider {
    position: absolute; inset: 0; border-radius: 999px; cursor: pointer;
    background: var(--color-border); transition: background-color var(--transition-fast);
  }
  .switch .slider::before {
    content: ''; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px;
    border-radius: 50%; background: #fff; box-shadow: 0 1px 2px rgba(15, 23, 42, 0.2);
    transition: transform var(--transition-fast);
  }
  .switch input:checked + .slider { background: var(--color-primary); }
  .switch input:checked + .slider::before { transform: translateX(16px); }
  .switch input:disabled + .slider { opacity: 0.5; cursor: not-allowed; }
  .switch input:focus-visible + .slider { outline: 2px solid var(--color-primary); outline-offset: 2px; }

  @media (max-width: 560px) {
    .profile { display: grid; gap: 14px; }
    .kv-list > div { display: grid; gap: 4px; }
    .email-cell { align-items: flex-start; }
  }
</style>
