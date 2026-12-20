<script lang="ts">
  // 邀请页(无壳):被邀请人打开 /invite/:token,先 resolve 校验链接,再按身份分流。
  //  · 已登录 → 直接用现有账号接受邀请加入部门(不新建账号,调岗/跨部门旧人走这条);
  //  · 未登录 → 自助注册并加入,同时给老账号留「登录后加入」的出口。
  // 链接默认一次性:名额用完 resolve 就返回 404,不必等到提交才报错。
  // (auth) 组不挂 ToastHost,本页自己挂一个,校验/提交反馈才有出口。
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { acceptInvite, resolveInvite, registerByInvite, type InviteResolveInfo } from '$lib/api/invites';
  import { ApiClientError } from '$lib/api/client';
  import { session } from '$lib/features/auth/session.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import ToastHost from '$lib/features/ui/ToastHost.svelte';
  import BrandMark from '$lib/components/BrandMark.svelte';

  const token = $derived(String(page.params.token ?? ''));
  // 登录后回到本页,继续走「接受邀请」;不直接进总览,否则邀请就白打开了。
  const loginUrl = $derived(`/login?redirect=${encodeURIComponent(`/invite/${token}`)}`);

  let checking = $state(true);
  // resolve 失败时展示后端给的 message(404 即「邀请链接已失效或不存在」)
  let invalidMessage = $state('');
  let info = $state<InviteResolveInfo | null>(null);
  const loggedIn = $derived(Boolean(session.accessToken));

  let displayName = $state('');
  let account = $state('');
  let password = $state('');
  let confirmPassword = $state('');
  let submitting = $state(false);
  let joining = $state(false);
  // 注册撞上「账号已存在」:这不是错误,是走错门了,直接把登录入口摆出来。
  let accountExists = $state(false);

  onMount(async () => {
    try {
      info = (await resolveInvite(token)).data;
    } catch (error) {
      invalidMessage = error instanceof Error ? error.message : '邀请链接已失效或不存在';
    } finally {
      checking = false;
    }
  });

  async function join() {
    joining = true;
    try {
      const result = (await acceptInvite(token)).data;
      toast.success(result.already_member ? `你已经在「${result.department_name}」里` : `已加入「${result.department_name}」`);
      await goto('/dashboard');
    } catch (error) {
      toastErr(error, '加入失败');
    } finally {
      joining = false;
    }
  }

  function switchAccount() {
    // 换账号前先清掉当前会话:否则登录页看到 accessToken 会直接把这个人送回原账号。
    session.clear();
    void goto(loginUrl);
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    accountExists = false;
    const missing = [
      !displayName.trim() && '姓名',
      !account.trim() && '登录账号',
      !password && '密码',
      !confirmPassword && '确认密码'
    ].filter((x): x is string => Boolean(x));
    if (missing.length) {
      toast.error(`请先填写：${missing.join('、')}`);
      return;
    }
    if (password !== confirmPassword) {
      toast.error('两次输入的密码不一致');
      return;
    }
    submitting = true;
    try {
      const response = await registerByInvite({ token, account: account.trim(), display_name: displayName.trim(), password });
      session.set(response.data);
      toast.success('注册成功，欢迎加入');
      await goto('/dashboard');
    } catch (error) {
      if (error instanceof ApiClientError && (error.status === 409 || error.message.includes('账号已存在'))) {
        accountExists = true;
        return;
      }
      toastErr(error, '注册失败');
    } finally {
      submitting = false;
    }
  }
</script>

<main class="login-page">
  {#if checking}
    <section class="login-card" aria-busy="true">
      <BrandMark size={40} name english />
      <p class="muted-note">正在验证邀请链接…</p>
    </section>
  {:else if invalidMessage}
    <section class="login-card">
      <BrandMark size={40} name english />
      <svg class="invalid-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="12" cy="12" r="10" /><path d="m4.9 4.9 14.2 14.2" />
      </svg>
      <h1>邀请链接已失效或不存在</h1>
      <!-- 非 404 类错误(如网络异常)补充说明,避免与标题重复 -->
      {#if invalidMessage !== '邀请链接已失效或不存在'}<p class="muted-note">{invalidMessage}</p>{/if}
      <a class="btn btn-primary goto-login" href="/login">去登录</a>
    </section>
  {:else if info}
    <section class="login-card" aria-labelledby="invite-title">
      <BrandMark size={40} name english />
      <h1 id="invite-title">{info.inviter_name} 邀请你加入团队</h1>
      {#if info.department_name}
        <p class="join-dept">你将加入 <strong>{info.department_name}</strong></p>
      {/if}

      {#if loggedIn}
        <button class="btn btn-primary" type="button" onclick={() => void join()} disabled={joining}>
          {joining ? '正在加入…' : '用当前账号加入'}
        </button>
        <p class="muted-note">
          加入后会以你现有的账号和权限进入，不会新建账号。
          <button class="link-btn" type="button" onclick={switchAccount}>不是这个账号？换账号登录</button>
        </p>
      {:else}
        {#if accountExists}
          <div class="exists-hint" role="alert">
            这个账号已经存在，直接登录即可用原身份加入，不需要重新注册。
            <a class="btn btn-primary goto-login" href={loginUrl}>去登录并加入</a>
          </div>
        {/if}
        <form onsubmit={submit}>
          <label>
            姓名
            <input bind:value={displayName} autocomplete="name" placeholder="请输入姓名" />
          </label>
          <label>
            登录账号
            <input bind:value={account} autocomplete="username" placeholder="2-64 字符" />
          </label>
          <label>
            密码
            <input bind:value={password} type="password" autocomplete="new-password" placeholder="至少 8 个字符" />
          </label>
          <label>
            确认密码
            <input bind:value={confirmPassword} type="password" autocomplete="new-password" placeholder="再输入一次密码" />
          </label>
          <button class="btn btn-primary" type="submit" disabled={submitting}>
            {submitting ? '注册中…' : '注册并登录'}
          </button>
        </form>
        <p class="muted-note">
          已有账号？
          <a href={loginUrl}>登录后加入</a>
        </p>
      {/if}
    </section>
  {/if}
</main>

<ToastHost />

<style>
  /* 与登录页同一套骨架:居中卡片 + 44px 宽松输入框 */
  .login-page { display: grid; place-items: center; min-height: 100vh; padding: 24px; background: var(--color-bg); }
  .login-card { display: grid; gap: 14px; width: min(100%, 420px); padding: 28px; background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-lg); box-shadow: var(--shadow-md); }
  h1 { margin: 0; }
  form { display: grid; gap: 14px; }
  label { display: grid; gap: 6px; font-weight: 500; }
  input { border: 1px solid var(--color-border); border-radius: var(--radius-md); padding: 11px 12px; min-height: 44px; box-sizing: border-box; color: var(--color-text); background: var(--color-surface); }
  input:focus { outline: 3px solid var(--color-primary-soft); border-color: var(--color-primary); }
  button.btn { border: 0; cursor: pointer; min-height: 44px; font-size: 14px; }
  button:disabled { cursor: wait; opacity: .65; }
  .muted-note { margin: 0; color: var(--color-text-muted); font-size: 14px; line-height: 1.6; }
  .muted-note a { color: var(--color-primary-strong); }
  .join-dept { margin: -4px 0 0; font-size: 14px; color: var(--color-primary-strong); }
  .join-dept strong { color: var(--color-primary-strong); font-weight: 600; }
  .invalid-icon { width: 40px; height: 40px; color: var(--color-text-muted); opacity: 0.6; }
  .goto-login { display: grid; place-items: center; min-height: 44px; text-decoration: none; font-size: 14px; }
  .link-btn { padding: 0; border: 0; background: none; color: var(--color-primary-strong); font: inherit; cursor: pointer; text-decoration: underline; text-underline-offset: 2px; }
  .exists-hint { display: grid; gap: 10px; padding: 12px; border: 1px solid var(--color-border); border-radius: var(--radius-md); background: var(--color-hover); font-size: 14px; color: var(--color-text); }
</style>
