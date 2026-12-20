<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import AppShell from '$lib/components/app-shell/AppShell.svelte';
  import ForcePasswordGate from '$lib/components/ForcePasswordGate.svelte';
  import OnboardingTour from '$lib/components/OnboardingTour.svelte';
  import { me } from '$lib/api/auth';
  import { ApiClientError } from '$lib/api/client';
  import { session } from '$lib/features/auth/session.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import DialogHost from '$lib/features/ui/DialogHost.svelte';
  import ToastHost from '$lib/features/ui/ToastHost.svelte';

  let { children } = $props();
  let ready = $state(false);
  let errorMessage = $state('');

  // 被拦下来时把「本来要去哪」一起带给登录页,登录成功后回得去
  // (要求:没登录进登录,登录完进总览或上一次跳登录前的那个界面)。
  // 只带 pathname + search、不带 origin —— 登录页那边只接受以单个 / 开头的站内相对路径,
  // 拼上 origin 反而会被那道校验挡掉。
  function loginHref() {
    return `/login?redirect=${encodeURIComponent(`${page.url.pathname}${page.url.search}`)}`;
  }

  onMount(async () => {
    if (!session.accessToken) {
      await goto(loginHref());
      return;
    }
    try {
      meStore.set((await me()).data);
    } catch (error) {
      errorMessage = error instanceof ApiClientError ? error.message : '登录状态验证失败';
      session.clear();
      // ⚠️ session 必须**先**清再跳:登录页会拿 accessToken 判断「已登录就直接送走」,
      //    顺序反了的话,带着失效 token 被弹到登录页的用户会被立刻弹回 dashboard,
      //    那边 me() 又失败再弹回来 —— 死循环。
      await goto(loginHref());
      return;
    } finally {
      ready = true;
    }
  });
</script>

{#if !ready}
  <main class="session-loading"><div class="loading-card"><span class="loading-dot"></span><strong>正在验证登录状态</strong><p>正在连接朴捷服务…</p></div></main>
{:else if meStore.current}
  {#if meStore.current.must_change_password}
    <!-- 首登/密码被重置的账号:只渲染改密门,不挂 AppShell —— 后端此刻也只放行 /me 与 /me/password -->
    <ForcePasswordGate />
  {:else}
    {@const embed = page.url.searchParams.get('embed') === '1'}
    {#if embed}
      <!-- 沉浸式:助手端 iframe 用的裸壳。wiki 页不消费 AppShell 的任何 context,
           协同/保存走模块单例 + session ⇒ 跳过外壳不影响功能。
           但必须保留 DialogHost / ToastHost:页内的 confirmDialog / toast 靠它们渲染,
           少了会让删除/回滚这类操作的 Promise 永不 resolve。OnboardingTour 锚点全在
           AppShell 里,embed 下定位失败 ⇒ 跳过。 -->
      <div class="embed-shell">{@render children()}</div>
      <DialogHost />
      <ToastHost />
    {:else}
      <AppShell user={meStore.current}>{@render children()}</AppShell>
      <!-- 成员首登导览:组件内部按角色与 onboarded_at 自判显隐,需 AppShell 已渲染(锚点在壳里)故挂其后 -->
      <OnboardingTour />
      <DialogHost />
      <ToastHost />
    {/if}
  {/if}
{:else if errorMessage}
  <main class="session-loading"><div class="loading-card"><strong>{errorMessage}</strong><a class="btn btn-primary" href="/login">返回登录</a></div></main>
{/if}

<style>
  /* 沉浸壳:替代 AppShell 的 content-scroll(那层有 16px 20px padding 和顶栏高度)。
     wiki 页自己的 .editor-page 按 calc(100vh - 96px) 算高,这里给足视口避免多一段空滚。
     ⚠️ padding 必须落在这层而不是 .ProseMirror:顶栏操作区、doc-title、正文、表格都要
        同一条左右边界；只给 ProseMirror 加 padding 会让标题/工具条继续贴 iframe 边。 */
  .embed-shell { min-height: 100vh; padding: 12px 20px 32px; box-sizing: border-box; }
  .embed-shell :global(.editor-page) { min-height: calc(100vh - 44px); }

  /* ── 助手端 iframe（embed=1）排版对齐本地预览 ──────────────────────────────
     云端用的是 Crepe 全局 theme：h1=2.625em(≈39px)、标题走 serif，塞进右栏
     ≈420px 的 iframe 里比本地预览(13px/19px)大一大截，两态观感割裂。
     这里只在 .embed-shell（embed 分支专属外壳）内追加紧凑 typography，数值逐项对齐
     agentd/ui-app WikiMarkdown.svelte；网站端普通 /wiki/<id> 不挂这个壳 ⇒ 完全不受影响。
     纯改 font / margin / color，不碰 ProseMirror 管的 DOM 结构 ⇒ 不触发 Yjs 乒乓。
     ⚠️ 特异性：Crepe theme + WikiEditor 已占 .crepe-host .milkdown .ProseMirror(≈0,4,0)，
        故这里多挂 .embed-shell 一层压过，否则覆盖不生效。 */
  .embed-shell :global(.milkdown) {
    --crepe-font-default: var(--font-ui);
    --crepe-font-title: var(--font-ui);
    --crepe-font-code: var(--font-mono);
  }
  /* 页面级标题 input：本地预览的标题栏是 13px 无衬线，云端 38px Georgia 是主要突兀源 */
  .embed-shell :global(.doc-title) {
    font-family: var(--font-ui); font-size: 16px; font-weight: 600; line-height: 1.4;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror) {
    padding: 4px 2px; font-family: var(--font-ui); font-size: 13px; line-height: 1.7;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h1) {
    font-family: var(--font-ui); font-weight: 600;
    font-size: 19px; line-height: 1.3; margin: 0 0 14px; padding: 0;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h2) {
    font-family: var(--font-ui); font-weight: 600;
    font-size: 16px; line-height: 1.4; margin: 24px 0 10px; padding: 0 0 6px;
    border-bottom: 0.5px solid var(--color-border-weak);
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h3) {
    font-family: var(--font-ui); font-weight: 600;
    font-size: 14px; line-height: 1.4; margin: 18px 0 8px; padding: 0;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h4),
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h5),
  .embed-shell :global(.crepe-host .milkdown .ProseMirror h6) {
    font-family: var(--font-ui); font-weight: 600;
    font-size: 13px; line-height: 1.4; margin: 14px 0 6px; padding: 0;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror p) {
    font-size: 13px; line-height: 1.7; margin: 9px 0; padding: 0;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror ul),
  .embed-shell :global(.crepe-host .milkdown .ProseMirror ol) {
    margin: 9px 0; padding-left: 20px;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror li) { margin: 3px 0; line-height: 1.7; }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror a) {
    color: var(--color-primary); text-decoration: none;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror strong) { font-weight: 600; }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror code) {
    font-family: var(--font-mono); font-size: 0.88em;
    padding: 1px 4px; border-radius: var(--radius-sm); background: var(--color-surface-sunken);
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror blockquote) {
    margin: 12px 0; padding: 8px 12px; box-sizing: border-box;
    border-left: 3px solid var(--color-primary);
    border-radius: 0 var(--radius-md) var(--radius-md) 0;
    background: var(--color-primary-soft); color: var(--color-text-secondary);
  }
  /* 本地用 border-left，Crepe 默认额外画一条 4px ::before 竖条，去掉避免双线 */
  .embed-shell :global(.crepe-host .milkdown .ProseMirror blockquote::before) { display: none; }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror blockquote p) { margin: 0; }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror table) {
    width: 100%; margin: 12px 0; font-size: 12px;
  }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror th),
  .embed-shell :global(.crepe-host .milkdown .ProseMirror td) { padding: 6px 9px; }
  .embed-shell :global(.crepe-host .milkdown .ProseMirror hr) { margin: 20px 0; }
  /* 代码块配色两端已一致，只把 12.5px 收到 12px；行号是编辑能力，保留 */
  .embed-shell :global(.crepe-host .milkdown .milkdown-code-block .cm-content) { font-size: 12px; }

  .session-loading { display: grid; place-items: center; min-height: 100vh; padding: 24px; background: var(--color-bg); }
  .loading-card { display: grid; gap: 10px; width: min(100%, 360px); padding: 28px; text-align: center; background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-lg); }
  .loading-card p { margin: 0; color: var(--color-text-muted); }
  /* ⚠️ 必须写成 .btn.btn-primary(复合)。2026-09-18 的提交 39deb2c 批量改名时
     把选择器里的类名也当纯文本换了(primary-button → btn btn-primary),漏掉一个点,
     于是变成「.loading-card 的后代 .btn,里面再套一个元素 btn-primary」—— 永远匹配不到,
     这条 margin 从此失效(「返回登录」按钮不再居中)。2026-10-01 修回。 */
  .loading-card .btn.btn-primary { margin: 8px auto 0; }
  .loading-dot { width: 12px; height: 12px; margin: 0 auto 2px; border-radius: 50%; background: var(--color-primary); box-shadow: 0 0 0 7px var(--color-primary-soft); animation: pulse 1.2s ease-in-out infinite; }
  @keyframes pulse { 50% { transform: scale(.75); opacity: .55; } }
</style>
