<script lang="ts">
  import { goto } from '$app/navigation';
  import { changePassword } from '$lib/api/auth';
  import { session } from '$lib/features/auth/session.svelte';
  import BrandMark from '$lib/components/BrandMark.svelte';

  // 首登强制改密门:(app)/+layout.svelte 在 must_change_password 为 true 时只渲染本组件,
  // 不挂 AppShell —— 后端此刻也只放行 /me 与 /me/password,挂上壳反而会刷出一串 403。
  let currentPassword = $state('');
  let newPassword = $state('');
  let confirmPassword = $state('');
  let submitting = $state(false);
  let errorMessage = $state('');
  let done = $state(false);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    errorMessage = '';
    if (!currentPassword || !newPassword) {
      errorMessage = '请输入当前密码和新密码';
      return;
    }
    if (newPassword.length < 8) {
      errorMessage = '新密码至少需要 8 个字符';
      return;
    }
    if (newPassword !== confirmPassword) {
      errorMessage = '两次输入的新密码不一致';
      return;
    }
    submitting = true;
    try {
      await changePassword(currentPassword, newPassword);
      done = true;
      // 改密成功后端会吊销该账号全部会话,本地会话同步清掉,回登录页用新密码重新登录
      session.clear();
      setTimeout(() => goto('/login'), 1200);
    } catch (error) {
      errorMessage = error instanceof Error ? error.message : '密码修改失败，请稍后再试';
    } finally {
      submitting = false;
    }
  }

  function signOut() {
    session.clear();
    goto('/login');
  }
</script>

<main class="gate-page">
  <section class="gate-card" aria-labelledby="gate-title">
    <BrandMark size={40} name english />
    {#if done}
      <h1 id="gate-title">密码已设置</h1>
      <p class="reason">正在前往登录页，请使用新密码重新登录…</p>
    {:else}
      <h1 id="gate-title">先设置你的密码</h1>
      <form onsubmit={submit}>
        <label>
          当前密码
          <input bind:value={currentPassword} type="password" autocomplete="current-password" placeholder="管理员提供的临时密码" />
        </label>
        <label>
          新密码
          <input bind:value={newPassword} type="password" autocomplete="new-password" placeholder="至少 8 个字符" />
        </label>
        <label>
          确认新密码
          <input bind:value={confirmPassword} type="password" autocomplete="new-password" placeholder="再输入一次" />
        </label>
        {#if errorMessage}
          <p class="error" role="alert">{errorMessage}</p>
        {/if}
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          {submitting ? '提交中…' : '设置密码'}
        </button>
      </form>
      <button class="sign-out" type="button" onclick={signOut}>退出登录</button>
    {/if}
  </section>
</main>

<style>
  .gate-page { display: grid; place-items: center; min-height: 100vh; padding: 24px; background: var(--color-bg); }
  .gate-card { display: grid; gap: 14px; width: min(100%, 420px); padding: 28px; background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-lg); box-shadow: var(--shadow-md); }
  h1 { margin: 0; }
  .reason { margin: 0; color: var(--color-text-secondary); line-height: 1.6; }
  form { display: grid; gap: 14px; }
  label { display: grid; gap: 6px; font-weight: 500; }
  input { border: 1px solid var(--color-border); border-radius: var(--radius-md); padding: 11px 12px; min-height: 44px; box-sizing: border-box; color: var(--color-text); background: var(--color-surface); }
  input:focus { outline: 3px solid var(--color-primary-soft); border-color: var(--color-primary); }
  button.btn { border: 0; cursor: pointer; min-height: 44px; font-size: 14px; }
  button:disabled { cursor: wait; opacity: .65; }
  .error { color: var(--color-danger); font-size: 14px; margin: 0; }
  .sign-out { justify-self: center; border: 0; background: none; padding: 4px 8px; color: var(--color-text-muted); font-size: 13px; cursor: pointer; }
  .sign-out:hover { color: var(--color-text); }
</style>
