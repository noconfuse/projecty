<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { exchangeAgentTicket } from '$lib/api/auth';
  import { session } from '$lib/features/auth/session.svelte';
  import { safeRedirectTarget } from '$lib/features/auth/redirect';
  import BrandMark from '$lib/components/BrandMark.svelte';

  let errorMessage = $state('');

  // 助手内置浏览器打开实体页时走这里：地址栏上带一张 5 分钟、用一次即焚的票，
  // 换到正常会话后立刻把票从地址栏抹掉（replaceState），再跳到目标页。
  // 票的签发与兑换见 `backend/src/modules/auth/agent_ticket.rs`。
  //
  // `theme` 参数（`dark`/`light`）：助手端把它当前主题传过来，让浮层里的网页端跟助手端
  // 主题一致。**只设 `dataset.theme`、不写 localStorage** —— 这个 iframe 跟网页端同 origin，
  // 落盘会覆盖用户自己在网页端选的主题（2026-10-26 用户：「应用这边主题和网页端主题保持一致」）。
  onMount(async () => {
    const t = page.url.searchParams.get('theme');
    if (t === 'light' || t === 'dark') {
      document.documentElement.dataset.theme = t;
    }
    const ticket = page.url.searchParams.get('ticket') ?? '';
    const to = safeRedirectTarget(page.url.searchParams.get('to'), page.url.origin);
    if (!ticket) {
      errorMessage = '缺少登录票据，请让助手重新打开这个页面。';
      return;
    }
    try {
      const response = await exchangeAgentTicket(ticket);
      session.set(response.data);
      await goto(to, { replaceState: true });
    } catch (error) {
      errorMessage = error instanceof Error ? error.message : '自动登录失败，请重新登录。';
    }
  });
</script>

<main class="agent-page">
  <section class="agent-card">
    <BrandMark size={36} name english />
    {#if errorMessage}
      <p class="error" role="alert">{errorMessage}</p>
      <a class="btn btn-primary" href="/login">去登录</a>
    {:else}
      <p class="hint">正在打开…</p>
    {/if}
  </section>
</main>

<style>
  .agent-page { display: grid; place-items: center; min-height: 100vh; padding: 24px; background: var(--color-bg); }
  .agent-card { display: grid; gap: 14px; justify-items: center; width: min(100%, 360px); padding: 28px; background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-lg); box-shadow: var(--shadow-md); }
  .hint { margin: 0; color: var(--color-text-muted); font-size: 14px; }
  .error { margin: 0; color: var(--color-danger); font-size: 14px; text-align: center; }
  .btn { min-height: 40px; }
</style>
