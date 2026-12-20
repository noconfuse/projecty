<!--
  `/` 不是页面,是个跳板:把访问者送到总览(/dashboard)。营销落地页已搬到 /landing。

  为什么不在这里判登录态 —— 判断逻辑只留一份。`/dashboard` 在 (app) 组里,
  由 (app)/+layout.svelte 统一做「有没有 token → 拉 me() → 失败就清 session 跳登录」,
  并且会把「本来要去哪」带成 /login?redirect=%2Fdashboard,登录后自动送回来。
  在这里再判一次,等于把同一件事写两遍,两边迟早不一致。

  ⚠️ 为什么用 goto(replaceState) 而不是 +page.ts 里的 `throw redirect(...)`:
  后者是 push 导航,历史栈里会留下 `/` 这一格。用户从 /landing 进来后按返回键 →
  回到 `/` → 又被弹到 /dashboard,返回键看起来是坏的。replaceState 把 `/` 那一格
  直接替换成 /dashboard,返回键就正常回到 /landing 了。
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';

  onMount(() => {
    void goto('/dashboard', { replaceState: true });
  });
</script>

<svelte:head>
  <title>朴捷</title>
</svelte:head>

<main class="root-redirect">
  <span class="loading-dot"></span>
  <p>正在进入总览…</p>
</main>

<style>
  /* 只在 JS 起来之前的一瞬间可见。align-content: center 不能省 —— 用 place-items: center
     时两个子元素会各自占一行 auto 行,默认 align-content: stretch 会把两行各撑到 50vh,
     圆点和文字就被拉到屏幕上下两半去了。 */
  .root-redirect {
    display: grid;
    justify-items: center;
    align-content: center;
    gap: 12px;
    min-height: 100vh;
    background: var(--color-bg);
  }
  .root-redirect p { margin: 0; color: var(--color-text-muted); font-size: 13px; }
  .loading-dot {
    width: 12px; height: 12px;
    border-radius: 50%;
    background: var(--color-primary);
    box-shadow: 0 0 0 7px var(--color-primary-soft);
    animation: pulse 1.2s ease-in-out infinite;
  }
  @keyframes pulse { 50% { transform: scale(.75); opacity: .55; } }
</style>
