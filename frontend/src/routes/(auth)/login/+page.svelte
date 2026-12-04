<!--
  登录页(/login,2026-11-08 第十一版:铅字海报)。

  第十版只是把字放大换色,那不叫艺术字(2026-11-08 用户:「我需要的是艺术字,
  你懂什么是艺术字吗?需要设计感」)。第十一版把 slogan 当**铅字印刷品**来做,
  手法全部来自印刷工艺本身,不靠滤镜:
  · **套印错位**:主色副本偏移 0.03em 垫在纸色字之后,模拟双色印刷机对位不准,
    字沿露出一圈琥珀色 —— 这一圈就是"印歪了"的证据,也是质感的来源;
  · **压痕**:上沿压暗、下沿提亮的 1px 位移阴影,让字像被活字压进纸里;
  · **空心描边**:副标只用 1.3px 轮廓,反之于实心大字,面积对比撑起版面;
  · **色标条**:底部四格油墨色卡,印刷厂对色用的东西。
  字体从黑体换成**宋体**(PJ Serif)—— 中文排印里只有宋体撑得起「印刷」两个字,
  黑体怎么排都还是网页。

  ⚠️ 视觉纪律(与 landing / assistant 一致):
  1. 本页属纸张世界,**固定暗色**,不跟随应用主题 —— 沿用 paper.css 的 .landing 令牌重声明;
      登录是入口/封面,过门之后才是跟随主题的工作台。
  2. **不画假 UI**:背景只是抽象的横条意象,不含任何伪造的界面元素。
  3. 文案能少则少(2026-11-08 用户):左列除品牌标外只有 slogan 一行字。

  档案编号接续:landing 001/002、docs 003/004、assistant 005/006,本页 007(板)/008(表)。

  ⚠️ 字体子集:PJ Display / PJ Serif 都按页内 h1/h2/h3 收字
  (scripts/build-display-font.py 已含本页),改 slogan 后要重跑,
  否则大字回退系统字体、粗细不一;Windows 上尤甚 —— 系统的 SimSun 放大后不能看。
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { login, demoAccounts, type DemoAccounts } from '$lib/api/auth';
  import { session } from '$lib/features/auth/session.svelte';
  import { safeRedirectTarget } from '$lib/features/auth/redirect';
  import BrandMark from '$lib/components/BrandMark.svelte';
  import '$lib/landing/paper.css';

  // 登录成功后去哪:优先回「上次被 (app)/+layout.svelte 拦下来的那一页」,否则进总览。
  // 判据（只认同源）见 `$lib/features/auth/redirect.ts` —— 那里记了为什么不能用前缀判断。
  const FALLBACK_TARGET = '/dashboard';
  function resolveTarget(): string {
    return safeRedirectTarget(page.url.searchParams.get('redirect'), page.url.origin, FALLBACK_TARGET);
  }

  // 已经登录的人打开 /login 就别停在登录框上了,直接送走。
  // ⚠️ 不会死循环:(app)/+layout.svelte 在跳登录页**之前**已经 session.clear(),
  //    所以带着失效 token 被弹过来的用户,这里读到的 accessToken 是 null,不会再被弹回去。
  // ⚠️ 带了 ?demo= 直达参数的不能急着送:当前登录人多半不是目标项目成员,
  //    直接送过去会看到空项目 —— 必须先换成指定的演示账号。
  onMount(() => {
    // landing 实景卡直达参数:?demo=账号&to=路径 —— 命中演示账号清单就自动填入并登录。
    // demo 参数只在演示面板 enabled(运维显式配置)时生效,正式部署环境自然失效。
    const demoParam = page.url.searchParams.get('demo');
    const toParam = page.url.searchParams.get('to');
    if (session.accessToken && !demoParam) {
      void goto(resolveTarget());
      return;
    }
    // 演示账号面板:仅在运维显式配置(演示环境/本地开发)时 enabled;失败静默,不挡登录主流程。
    demoAccounts().then((res) => {
      if (!res.data.enabled) {
        if (session.accessToken) void goto(resolveTarget());
        return;
      }
      demo = res.data;
      if (demoParam && res.data.accounts.some((item) => item.account === demoParam)) {
        // 总是换号重登:即使现有会话就是该演示账号,重登也只是多一次请求,
        // 换来「从 landing 点哪张卡就进哪个身份」的确定性。
        session.clear();
        fillDemo(demoParam);
        void doLogin(safeRedirectTarget(toParam, page.url.origin, FALLBACK_TARGET));
        return;
      }
      // demo 参数没命中(拼错/清单变了):按普通已登录处理。
      if (session.accessToken) void goto(resolveTarget());
    }).catch(() => {
      if (session.accessToken) void goto(resolveTarget());
    });
  });

  let account = $state('');
  let password = $state('');
  let submitting = $state(false);
  let errorMessage = $state('');
  let demo = $state<DemoAccounts | null>(null);

  function fillDemo(demoAccount: string) {
    account = demoAccount;
    password = demo?.password ?? '';
    errorMessage = '';
  }

  async function doLogin(target: string) {
    errorMessage = '';
    if (!account.trim() || !password) {
      errorMessage = '请输入账号和密码';
      return;
    }

    submitting = true;
    try {
      const response = await login(account.trim(), password);
      session.set(response.data);
      await goto(target);
    } catch (error) {
      errorMessage = error instanceof Error ? error.message : '登录失败，请稍后再试';
    } finally {
      submitting = false;
    }
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    void doLogin(resolveTarget());
  }

</script>

<svelte:head>
  <title>登录 · 朴捷</title>
  <meta name="description" content="登录朴捷：部署在公司内网的项目管理系统。" />
  <meta name="robots" content="noindex" />
  <link rel="preload" href="/fonts/pj-serif-900.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
  <link rel="preload" href="/fonts/pj-display-900.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
  <link rel="preload" href="/fonts/pj-display-700.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
</svelte:head>

<main class="landing login-page">
  <div class="grain" aria-hidden="true"></div>

  <div class="sheet">
    <!-- ── 左列:品牌板(铅字海报) ──────────────────────────
         构图纪律:纸面上只留**互相有关系**的元素 —— 头(品牌+档案号)、
         身(大字+副标)、底(色标条)。曾经放过的甘特条/菱形/虚线/方块
         全部撤掉(2026-11-08 用户:「零零散散的线条和点块,整体不搭」):
         它们互相没有关系,加起来就是散。纸的质感交给 grain 与齿孔带,
         大字独占整张纸,这才是海报。 -->
    <section class="plate" aria-labelledby="slogan">
      <header class="plate-head">
        <a href="/landing" class="plate-brand"><BrandMark size={30} /></a>
        <span class="plate-no" aria-hidden="true">FORM PROJ-80 · NO.007</span>
      </header>

      <!-- 艺术字:铅字套印。大字走宋体(PJ Serif),套印偏移/压痕全靠 text-shadow,
           不叠 DOM、不加滤镜 —— 见文件头「套印错位」与「压痕」。 -->
      <h1 id="slogan" class="slogan">
        <span class="slogan-big">朴捷</span>
      </h1>

      <div class="plate-foot" aria-hidden="true">
        <div class="ink-bar"><i></i><i></i><i></i><i></i></div>
        <span class="ink-note">4 COLOUR OVERPRINT</span>
      </div>
    </section>

    <!-- ── 右列:表单(奶油打孔卡) ────────────────────── -->
    <section class="form-side">
      <div class="paper-card form-card">
        <div class="card-meta">
          <span>FORM PROJ-80</span>
          <span class="card-meta-mid">PROJECTY · SIGN IN</span>
          <span>CARD NO. 008</span>
        </div>

        <h2 id="login-title">登录</h2>

        <form onsubmit={submit} aria-labelledby="login-title">
          <label>
            账号
            <input bind:value={account} autocomplete="username" placeholder="请输入账号" />
          </label>
          <label>
            密码
            <input bind:value={password} autocomplete="current-password" type="password" placeholder="请输入密码" />
          </label>
          {#if errorMessage}
            <p class="error" role="alert">{errorMessage}</p>
          {/if}
          <button class="submit" type="submit" disabled={submitting}>
            {submitting ? '登录中…' : '登录'}
          </button>
        </form>

        {#if demo}
          <section class="demo-panel" aria-label="演示账号">
            <p class="demo-title">演示账号<span>（点击自动填入，密码统一 <code>{demo.password}</code>）</span></p>
            <ul>
              {#each demo.accounts as item (item.account)}
                <li>
                  <button type="button" class="demo-account" onclick={() => fillDemo(item.account)}>
                    <strong>{item.account}</strong>
                    {#if item.label}<span>{item.label}</span>{/if}
                  </button>
                </li>
              {/each}
            </ul>
          </section>
        {/if}

        <p class="form-foot">
          <a href="/manual">使用手册</a>
          <span aria-hidden="true">·</span>
          <a href="/landing">返回官网</a>
        </p>
      </div>
    </section>
  </div>
</main>

<style>
  /* 本页只写两列版式与表单专有样式;纸张基底(令牌/grain/齿孔/paper-card/card-meta)
     全在 $lib/landing/paper.css,特异性纪律见该文件头。 */

  .login-page {
    display: block;
    min-height: 100vh;
  }

  .sheet {
    display: grid;
    /* 左列再宽一点:大字要占得住半张纸,不能缩在角落 */
    grid-template-columns: minmax(0, 1.18fr) minmax(0, 1fr);
    min-height: 100vh;
  }
  /* 网格子项默认 min-width:auto,会被卡片的定宽把整列撑破(390px 手机实测溢出),
     显式允许收缩 */
  .plate,
  .form-side {
    min-width: 0;
  }

  /* ── 左列:品牌板(铅字海报) ─────────────────────────── */
  .plate {
    position: relative;
    display: flex;
    flex-direction: column;
    /* 40px 起,让开视口左侧那条齿孔带(paper.css 固定 24px) */
    padding: 40px 56px 44px 64px;
    overflow: hidden;
  }

  /* 头:品牌标 + 档案号,一行排开 —— 顶部只有这一行东西 */
  .plate-head {
    position: relative;
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  .plate-brand {
    display: inline-flex;
    text-decoration: none;
  }
  .plate-no {
    font-family: var(--font-mono);
    font-size: 10.5px;
    letter-spacing: 0.2em;
    color: var(--color-text-muted);
  }

  /* ── 艺术字:把 slogan 当铅字印刷品排版 ────────────────
     不用伪元素叠层、不用滤镜 —— 套印与压痕全靠 text-shadow 的三条位移,
     顺序即层序(先列的在上层):压痕暗边 → 压痕亮边 → 主色套印副本。 */
  .slogan {
    position: relative;
    z-index: 1;
    /* 上下 auto:slogan 落视线上方一点,底部色标条被 margin-bottom:auto 推到纸底 */
    margin: auto 0;
    padding: 34px 0 30px;
    font-family: 'PJ Serif', 'Songti SC', STSong, serif;
    font-weight: 900;
    color: var(--color-text);
  }
  .slogan-big {
    display: block;
    /* 宋体字面自带内边距,负 0.035em 只做光学对齐 —— 之前 -0.17em 的「出血裁切」
       在这个比例下读起来像渲染坏了(2026-11-08 审视),弃用 */
    margin-left: -0.035em;
    /* 大到接近满宽:字站住了,剩下的空白才是构图;小了就只是角落里的一团 */
    font-size: clamp(110px, 21.5vw, 320px);
    line-height: 0.95;
    letter-spacing: -0.06em;
    text-shadow:
      0 -1px 0 rgba(0, 0, 0, 0.5),
      0 1px 0 rgba(255, 255, 255, 0.11),
      -0.021em 0.026em 0 var(--color-primary);
  }
  /* 底:印刷色标条 —— 对色用的四格油墨,只看不读;右边一行 mono 是它的「图例」 */
  .plate-foot {
    position: relative;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 14px;
    padding-top: 18px;
  }
  .ink-bar {
    display: flex;
    gap: 3px;
  }
  .ink-bar i {
    display: block;
    width: 22px;
    height: 11px;
  }
  .ink-bar i:nth-child(1) {
    background: var(--color-primary);
  }
  .ink-bar i:nth-child(2) {
    background: rgba(236, 231, 216, 0.88);
  }
  .ink-bar i:nth-child(3) {
    background: rgba(236, 231, 216, 0.4);
  }
  .ink-bar i:nth-child(4) {
    background: rgba(236, 231, 216, 0.12);
  }
  .ink-note {
    font-family: var(--font-mono);
    font-size: 10.5px;
    letter-spacing: 0.16em;
    color: var(--color-text-muted);
  }

  /* ── 右列:表单 ───────────────────────────────────── */
  .form-side {
    display: grid;
    place-items: center;
    padding: 48px 64px 48px 48px;
    /* 两列之间就是「撕纸的地方」:一条齿孔虚线 */
    border-left: 1px dashed var(--color-border);
  }
  .form-card {
    /* max-width 而非 min(100%,424px):后者会把 424 写进列的最小内容宽度,窄屏溢出 */
    width: 100%;
    max-width: 424px;
    padding: 30px 34px 26px;
  }
  .form-card .card-meta {
    margin-bottom: 26px;
    /* 窄卡装不下 0.18em 的档案行字距,收紧并禁止折行(折行比缩字难看) */
    letter-spacing: 0.08em;
    white-space: nowrap;
  }
  .form-card h2 {
    margin: 0 0 8px;
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 900;
    font-size: 30px;
    letter-spacing: -0.01em;
    color: var(--color-paper-ink);
  }
  form {
    display: grid;
    gap: 14px;
    /* 原 .form-hint 是「没有账号找管理员开通」的废话提示，删掉后由这里补回
       标题与表单之间的呼吸（与 h2 的 8px 下边距折叠后实际 24px）。 */
    margin-top: 24px;
  }
  label {
    display: grid;
    gap: 6px;
    font-size: 13px;
    font-weight: 500;
    color: var(--color-paper-ink-2);
  }
  input {
    min-height: 44px;
    padding: 11px 12px;
    box-sizing: border-box;
    border: 1px solid var(--color-paper-line);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, #fff 62%, var(--color-paper));
    color: var(--color-paper-ink);
    font-family: inherit;
    font-size: 14px;
  }
  input::placeholder {
    color: color-mix(in srgb, var(--color-paper-ink) 34%, transparent);
  }
  input:focus {
    outline: 3px solid var(--color-primary-soft);
    border-color: var(--color-primary);
  }
  /* 奶油卡上的主按钮:墨底纸字(全局 .btn-primary 是「浅底深字」,在纸上一片糊) */
  .submit {
    min-height: 46px;
    margin-top: 4px;
    border: 0;
    border-radius: var(--radius-md);
    background: var(--color-paper-ink);
    color: var(--color-paper);
    font-family: inherit;
    font-size: 14.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    cursor: pointer;
    transition: background-color 160ms var(--ease-out-quart, ease);
  }
  .submit:hover:not(:disabled) {
    background: color-mix(in srgb, var(--color-paper-ink) 86%, #000);
  }
  .submit:disabled {
    cursor: wait;
    opacity: 0.62;
  }
  .error {
    margin: 0;
    font-size: 13px;
    color: #a4342b;
  }

  .demo-panel {
    display: grid;
    gap: 10px;
    margin-top: 22px;
    padding-top: 18px;
    border-top: 1px dashed var(--color-paper-line);
  }
  .demo-title {
    margin: 0;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--color-paper-ink-2);
  }
  .demo-title span {
    font-weight: 400;
    color: var(--color-paper-muted);
  }
  .demo-title code {
    padding: 0 4px;
    border: 1px solid var(--color-paper-line);
    border-radius: 3px;
    background: color-mix(in srgb, #fff 55%, var(--color-paper));
    font-family: var(--font-mono);
    font-size: 11.5px;
  }
  .demo-panel ul {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .demo-account {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--color-paper-line);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, #fff 40%, var(--color-paper));
    font-family: inherit;
    text-align: left;
    cursor: pointer;
    transition: border-color 160ms var(--ease-out-quart, ease);
  }
  .demo-account:hover {
    border-color: var(--color-primary);
    background: color-mix(in srgb, var(--color-primary) 14%, var(--color-paper));
  }
  .demo-account strong {
    font-size: 12.5px;
    color: var(--color-paper-ink);
  }
  .demo-account span {
    font-size: 11.5px;
    color: var(--color-paper-muted);
  }

  .form-foot {
    display: flex;
    gap: 8px;
    justify-content: center;
    margin: 22px 0 0;
    padding-top: 16px;
    border-top: 1px solid var(--color-paper-line);
    font-size: 12px;
    color: var(--color-paper-muted);
  }
  .form-foot a {
    color: var(--color-paper-ink-2);
    text-decoration: none;
    border-bottom: 1px dotted var(--color-paper-line);
  }
  .form-foot a:hover {
    color: var(--color-paper-ink);
    border-bottom-color: var(--color-paper-ink);
  }

  /* ── 窄屏:上下两段,示意图让位,保留主张与表单 ───── */
  @media (max-width: 1180px) {
    .plate,
    .form-side {
      padding-left: 44px;
      padding-right: 44px;
    }
    .slogan {
      padding: 28px 0;
    }
  }

  @media (max-width: 960px) {
    .sheet {
      grid-template-columns: 1fr;
      min-height: 0;
    }
    .plate {
      padding: 34px 24px 30px;
    }
    .slogan {
      padding: 24px 0 28px;
    }
    .slogan-big {
      font-size: clamp(76px, 19.5vw, 118px);
      margin-left: -0.03em;
    }
    .plate-foot {
      padding-top: 14px;
    }
    .form-side {
      place-items: start center;
      padding: 32px 20px 56px;
      border-left: 0;
      border-top: 1px dashed var(--color-border);
    }
    .form-card {
      padding: 26px 22px 22px;
    }
    .form-card .card-meta {
      margin-bottom: 20px;
      letter-spacing: 0.1em;
    }
    .form-card .card-meta-mid {
      display: none;
    }
  }
</style>
