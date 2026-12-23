<!--
  Projecty Agent 产品内页（/assistant）。

  为什么是内页而不是独立站：Agent 要连 Projecty 后端才能用（任务、评审、交接单、
  API Key 都在主站），独立落地页会把「先有账号」这段解释拉长；开源仓库的 README
  已经承担了介绍与安装说明，这里只负责「是什么 + 下载 + 三步上手」。

  视觉沿用 /landing 的碳面 + 琥珀 + 单据印刷语言，但实现刻意更轻：
  不复刻孔阵/打字动效，只保留 mono 编号、分节线、纸卡与固定暗色。
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { copyText } from '$lib/utils/clipboard';
  import workbench from '$lib/assistant-shots/assistant-01-workbench.png';

  let page: HTMLElement;

  onMount(() => {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;

    const ease = 'cubic-bezier(.25,1,.5,1)';
    const animations: Animation[] = [];

    page.querySelectorAll<HTMLElement>('[data-enter]').forEach((el, index) => {
      animations.push(
        el.animate(
          [
            { opacity: 0, transform: 'translateY(10px)' },
            { opacity: 1, transform: 'translateY(0)' },
          ],
          { duration: 520, delay: index * 60, easing: ease, fill: 'backwards' },
        ),
      );
    });

    // 唯一主动作：界面像行式打印纸一样，从上往下输出；不是通用的漂浮动效。
    const heroPrint = page.querySelector<HTMLElement>('[data-print]');
    if (heroPrint) {
      animations.push(
        heroPrint.animate(
          [
            { opacity: 0.35, clipPath: 'inset(0 0 100% 0)' },
            { opacity: 1, clipPath: 'inset(0 0 0 0)' },
          ],
          { duration: 720, delay: 160, easing: ease, fill: 'backwards' },
        ),
      );
    }

    const prints = Array.from(page.querySelectorAll<HTMLElement>('[data-print-reveal]'));
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const el = entry.target as HTMLElement;
          animations.push(
            el.animate(
              [
                { opacity: 0.3, clipPath: 'inset(0 0 100% 0)' },
                { opacity: 1, clipPath: 'inset(0 0 0 0)' },
              ],
              {
                duration: 640,
                delay: Math.min(prints.indexOf(el), 2) * 70,
                easing: ease,
                fill: 'backwards',
              },
            ),
          );
          observer.unobserve(el);
        }
      },
      { threshold: 0.16 },
    );
    prints.forEach((el) => observer.observe(el));

    return () => {
      observer.disconnect();
      animations.forEach((animation) => animation.cancel());
    };
  });

  const REPO = 'https://github.com/noconfuse/projecty';
  const RELEASES = `${REPO}/releases/latest`;

  // 下载主入口改成一行安装命令：脚本自动探测平台、装运行器 + 桌面入口 + MCP 插件，
  // Windows 还会自己拉 WebView2Loader.dll —— 用户不用在十几个 asset 里挑，也不会缺 DLL
  // 双击没反应。地址用当前站点 origin，后端按请求 Host 注入脚本，用户不用手填。
  // prerender=true：构建期没有 window，origin / 平台探测放进 onMount，首帧先渲染占位
  // （{#if origin}），避免 hydration 时文本对不上。
  let origin = $state('');
  let os = $state<'unix' | 'win'>('unix');
  const isWin = $derived(os === 'win');
  const unixCmd = $derived(`curl -fsSL ${origin}/api/v1/agent-skills/projecty/install.sh | sh`);
  const winCmd = $derived(`irm ${origin}/api/v1/agent-skills/projecty/install.ps1 | iex`);
  const installCmd = $derived(isWin ? winCmd : unixCmd);
  let copied = $state(false);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;
  onMount(() => {
    origin = window.location.origin;
    const hint =
      (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform ??
      navigator.platform ??
      navigator.userAgent;
    os = /win/i.test(hint) ? 'win' : 'unix';
    return () => clearTimeout(copyTimer);
  });
  async function copyCmd() {
    const ok = await copyText(installCmd);
    copied = ok;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => (copied = false), 1600);
  }

  const steps = [
    {
      n: '01',
      title: '获取',
      body: '复制一行命令装好运行器（Windows 的 WebView2 依赖也会自动处理）；也可从 GitHub Release 手动挑文件，或克隆仓库按 README 构建。',
    },
    {
      n: '02',
      title: '接模型',
      body: '支持任意 OpenAI 兼容接口，填 Base URL 与 Key 即可；也可以接本地模型。',
    },
    {
      n: '03',
      title: '连项目',
      body: '填入 Projecty 地址与 API Key，任务、评审和交接单直接进会话。',
    },
  ];

  const caps = [
    {
      k: 'ENTRY',
      title: '多入口，同一套运行时',
      body: '桌面、群机器人、无头 CLI、MCP / ACP 客户端共用会话、身份与记忆，换个入口继续干。',
    },
    {
      k: 'SCHEDULE',
      title: '定时与无人值守',
      body: '按日历排程跑任务，结果回写到项目里；下班后也在推进，不需要守着窗口。',
    },
    {
      k: 'GOVERN',
      title: '治理原生',
      body: '写操作走审批，工具调用留审计，权限按 agent 身份收口 —— 不是事后补的插件。',
    },
  ];
</script>

<svelte:head>
  <title>Projecty Agent · 常驻桌面的 AI 团队成员</title>
  <meta
    name="description"
    content="Projecty Agent 是开源的桌面 agent 运行时：接任意 OpenAI 兼容模型，连上项目，任务产出走评审、进交接单。AGPL-3.0。"
  />
</svelte:head>

<main class="agent-page" bind:this={page}>
  <header class="nav">
    <div class="nav-inner">
      <a href="/landing" class="brand">Projecty Agent</a>
      <nav class="nav-links" aria-label="主导航">
        <a href="#screens">界面</a>
        <a href="#steps">上手</a>
        <a href="#caps">能力</a>
        <a href="/manual" target="_blank" rel="noopener noreferrer">使用手册</a>
      </nav>
      <a href={REPO} class="nav-cta" target="_blank" rel="noopener noreferrer">GitHub</a>
    </div>
  </header>

  <!-- 首屏：左文案 + 右真实界面。截图是产品本身，不是渲染图。 -->
  <section class="hero">
    <div class="wrap hero-grid">
      <div class="hero-copy">
        <p class="kicker" data-enter>Projecty Agent · APACHE-2.0</p>
        <h1 data-enter>让 AI 成为团队里<br />真正能干活的一员</h1>
        <p class="lede" data-enter>
          常驻桌面的 agent 运行时。接你的模型，连你的项目，产出走评审、进交接单。
          单文件安装，数据留在本机。
        </p>

        <div class="install-card" id="download" data-enter>
          <div class="install-head">
            <span class="install-kicker">安装</span>
            <div class="os-switch" role="group" aria-label="安装平台">
              <button type="button" class:active={!isWin} onclick={() => (os = 'unix')}>macOS / Linux</button>
              <button type="button" class:active={isWin} onclick={() => (os = 'win')}>Windows</button>
            </div>
          </div>
          {#if origin}
            <div class="cmd">
              <!-- 两条命令叠在同一个格子里：容器高度取较长那条，切换平台时宽高都不跳。
                   隐藏的那条用 visibility:hidden（仍占位、不可选中、不进无障碍树）。 -->
              <pre><code class:off={isWin}>{unixCmd}</code><code class:off={!isWin}>{winCmd}</code></pre>
              <button type="button" class="copy" onclick={() => void copyCmd()} aria-label="复制安装命令">
                {copied ? '已复制' : '复制'}
              </button>
            </div>
          {:else}
            <div class="cmd cmd-placeholder"><pre><code>加载安装命令…</code></pre></div>
          {/if}
          <p class="install-note">一行命令装好运行器、桌面入口和 MCP 插件；Windows 的 WebView2 依赖也会自动处理。</p>
          <div class="install-links">
            <a href={RELEASES} target="_blank" rel="noopener noreferrer">手动下载所有产物 →</a>
            <a href="{REPO}#安装" target="_blank" rel="noopener noreferrer">安装说明</a>
          </div>
        </div>
      </div>

      <figure class="shot" data-print>
        <img
          src={workbench}
          alt="Projecty Agent完整工作台：会话、项目、动态与工具"
          width="1024"
          height="640"
          loading="eager"
        />
        <figcaption>FIG. 01 — 会话、项目与工具在同一个工作台</figcaption>
      </figure>
    </div>
  </section>

  <!-- 真实界面图证：完整显示，不裁掉设置项或操作边界。 -->
  <section id="screens" class="prints">
    <div class="wrap">
      <div class="section-head">
        <span class="section-no">02</span>
        <h2>从产品里直接截下来的三个画面</h2>
      </div>
      <div class="print-grid">
        <figure class="print-card" data-print-reveal>
          <div class="print-frame">
            <img
              src="/screenshots/assistant-onboarding.png"
              alt="Projecty Agent的连接配置界面"
              width="1024"
              height="768"
              loading="lazy"
              decoding="async"
            />
          </div>
          <figcaption>
            <span>PRINT 01 · 添加连接</span>
            <span>API Key 与模型，一次配完</span>
          </figcaption>
        </figure>
        <figure class="print-card" data-print-reveal>
          <div class="print-frame">
            <img
              src="/screenshots/assistant-schedule.png"
              alt="Projecty Agent的新建定时任务界面"
              width="1120"
              height="1400"
              loading="lazy"
              decoding="async"
            />
          </div>
          <figcaption>
            <span>PRINT 02 · 定时任务</span>
            <span>每天、每周、每月或按间隔触发</span>
          </figcaption>
        </figure>
        <figure class="print-card" data-print-reveal>
          <div class="print-frame">
            <img
              src="/screenshots/assistant-unattended.png"
              alt="Projecty Agent的无人值守规则设置"
              width="672"
              height="840"
              loading="lazy"
              decoding="async"
            />
          </div>
          <figcaption>
            <span>PRINT 03 · 无人值守</span>
            <span>待办、评审和 @我 的处理边界</span>
          </figcaption>
        </figure>
      </div>
    </div>
  </section>

  <!-- 三步上手 -->
  <section id="steps" class="steps">
    <div class="wrap">
      <div class="section-head">
        <span class="section-no">03</span>
        <h2>三步开始</h2>
      </div>
      <ol class="step-list">
        {#each steps as s}
          <li>
            <span class="step-no">{s.n}</span>
            <h3>{s.title}</h3>
            <p>{s.body}</p>
          </li>
        {/each}
      </ol>
    </div>
  </section>

  <!-- 能力 -->
  <section id="caps" class="caps">
    <div class="wrap">
      <div class="section-head">
        <span class="section-no">04</span>
        <h2>它和直接用聊天窗口的区别</h2>
      </div>
      <div class="cap-grid">
        {#each caps as c}
          <article class="cap-card">
            <span class="cap-k">{c.k}</span>
            <h3>{c.title}</h3>
            <p>{c.body}</p>
          </article>
        {/each}
      </div>
    </div>
  </section>

  <!-- 收尾 -->
  <section class="cta">
    <div class="wrap cta-inner">
      <p class="cta-line">装好就能用，代码也是你的。</p>
      <div class="cta-actions">
        <a class="dl dl-primary" href="#download">
          <span class="dl-os">安装</span>
          <span class="dl-note">命令</span>
        </a>
        <a class="ghost" href="/manual" target="_blank" rel="noopener noreferrer">阅读使用手册</a>
      </div>
    </div>
  </section>

  <footer class="footer">
    <div class="wrap footer-inner">
      <span>Projecty Agent · AGPL-3.0</span>
      <nav aria-label="相关链接">
        <a href={REPO} target="_blank" rel="noopener noreferrer">源码</a>
        <a href="/manual" target="_blank" rel="noopener noreferrer">手册</a>
        <a href="/landing">返回 Projecty</a>
      </nav>
    </div>
  </footer>
</main>

<style>
  /* 固定暗色：和 /landing 一样，营销页不跟随应用主题开关。 */
  .agent-page {
    --wrap: 1120px;
    /* 固定暗色：不跟随应用主题；与本页四张暗色实拍保持一致。 */
    color-scheme: dark;
    --color-bg: #101418;
    --color-surface: #171c23;
    --color-surface-raised: #1d232b;
    --color-surface-sunken: #0b0e12;
    --color-border: #2b323c;
    --color-border-strong: #3a424e;
    --color-border-weak: #232931;
    --color-text: #ece7d8;
    --color-text-secondary: #c9c4b4;
    --color-text-muted: #91938a;
    --color-primary: #e9a13b;
    --color-primary-strong: #f2b45c;
    --color-on-primary: #1e2320;
    --color-hover: rgba(255, 255, 255, 0.05);
    min-height: 100dvh;
    background: var(--color-bg);
    color: var(--color-text);
    font-family: var(--font-ui);
    line-height: 1.6;
  }

  .wrap {
    width: min(var(--wrap), calc(100% - 48px));
    margin: 0 auto;
  }

  /* ---------- 导航 ---------- */
  .nav {
    position: sticky;
    top: 0;
    z-index: 20;
    background: color-mix(in srgb, var(--color-bg) 86%, transparent);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid var(--color-border-weak);
  }
  .nav-inner {
    display: flex;
    align-items: center;
    gap: 24px;
    height: 64px;
    width: min(var(--wrap), calc(100% - 48px));
    margin: 0 auto;
  }
  .brand {
    font-family: var(--font-mono);
    font-size: 13px;
    letter-spacing: 0.12em;
    color: var(--color-text);
    text-decoration: none;
  }
  .nav-links {
    display: flex;
    gap: 22px;
    margin-left: auto;
  }
  .nav-links a {
    font-size: 13px;
    color: var(--color-text-muted);
    text-decoration: none;
  }
  .nav-links a:hover {
    color: var(--color-text);
  }
  .nav-cta {
    font-size: 13px;
    color: var(--color-text);
    text-decoration: none;
    padding: 7px 14px;
    border: 1px solid var(--color-border);
    border-radius: 3px;
  }
  .nav-cta:hover {
    background: var(--color-hover);
  }

  /* ---------- 首屏 ---------- */
  .hero {
    padding: 72px 0 68px;
  }
  .hero-grid {
    display: grid;
    grid-template-columns: 0.88fr 1.12fr;
    gap: 48px;
    align-items: center;
  }
  /* grid item 默认 min-width:auto，会被 .cmd 里那条不换行的命令撑到 min-content 宽度：
     macOS 与 Windows 两条命令长度不同，切换时整块安装面板宽度就跟着跳。
     归零后列宽只由 fr 决定，命令改为在固定宽度内折行显示。 */
  .hero-grid > * {
    min-width: 0;
  }
  .kicker {
    margin: 0 0 20px;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.18em;
    color: var(--color-primary);
  }
  h1 {
    margin: 0 0 22px;
    font-size: clamp(32px, 4.2vw, 52px);
    line-height: 1.14;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .lede {
    margin: 0 0 30px;
    max-width: 30em;
    font-size: 15px;
    color: var(--color-text-secondary);
  }

  /* 下载主入口：一行命令 + 平台切换 + 复制。不再直接甩 Release 页——
     十几个 asset 难挑，Windows 还缺 DLL；Release 只留作「手动挑文件」备选。 */
  .install-card {
    margin-bottom: 16px;
    padding: 16px;
    border: 1px solid var(--color-border);
    border-radius: 4px;
    background: var(--color-surface);
  }
  .install-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
  }
  .install-kicker {
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--color-primary);
  }
  .os-switch {
    display: inline-flex;
    padding: 1px;
    border: 1px solid var(--color-border);
    border-radius: 3px;
    background: var(--color-surface-sunken);
  }
  .os-switch button {
    padding: 3px 10px;
    border: none;
    border-radius: 2px;
    background: none;
    font-size: 11px;
    color: var(--color-text-muted);
    cursor: pointer;
  }
  .os-switch button.active {
    background: var(--color-primary);
    color: var(--color-on-primary);
    font-weight: 600;
  }
  .cmd {
    position: relative;
  }
  .cmd pre {
    margin: 0;
    padding: 10px 12px;
    padding-right: 60px;
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border);
    border-radius: 3px;
    /* 两条命令叠在同一格：容器尺寸 = 较长那条，切平台时面板宽高都不动。 */
    display: grid;
    overflow: hidden;
  }
  .cmd code {
    grid-area: 1 / 1;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    /* 折行显示完整命令：命令不再靠撑宽面板来「一行看全」。 */
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--color-text);
  }
  .cmd code.off {
    visibility: hidden;
  }
  .cmd-placeholder code {
    color: var(--color-text-muted);
  }
  .cmd .copy {
    position: absolute;
    top: 6px;
    right: 6px;
    padding: 4px 10px;
    border: 1px solid var(--color-border);
    border-radius: 3px;
    background: var(--color-surface);
    font-size: 11px;
    color: var(--color-text-secondary);
    cursor: pointer;
  }
  .cmd .copy:hover {
    color: var(--color-text);
    border-color: var(--color-border-strong);
  }
  .install-note {
    margin: 10px 0 0;
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .install-links {
    display: flex;
    flex-wrap: wrap;
    gap: 18px;
    margin-top: 10px;
    font-size: 12px;
  }
  .install-links a {
    color: var(--color-text-secondary);
    text-decoration: none;
    border-bottom: 1px solid var(--color-border-strong);
    padding-bottom: 1px;
  }
  .install-links a:hover {
    color: var(--color-text);
    border-color: var(--color-text-secondary);
  }
  .dl {
    display: inline-flex;
    align-items: center;
    gap: 0;
    box-sizing: border-box;
    min-height: 38px;
    padding: 8px 14px;
    border: 1px solid var(--color-border);
    border-radius: 3px;
    background: var(--color-surface);
    text-decoration: none;
    transition: border-color 150ms, background 150ms, transform 150ms;
  }
  .dl:hover {
    border-color: var(--color-primary);
    background: var(--color-surface-raised);
    transform: translateY(-1px);
  }
  .dl-os {
    font-size: 13px;
    font-weight: 600;
    color: var(--color-text);
  }
  .dl-note {
    font-family: var(--font-mono);
    font-size: 9px;
    letter-spacing: 0.08em;
    color: var(--color-text-muted);
  }
  .dl-note::before {
    content: '/';
    margin: 0 8px;
    opacity: 0.45;
  }
  .dl-primary {
    background: var(--color-primary);
    border-color: var(--color-primary);
  }
  .dl-primary .dl-os {
    color: var(--color-on-primary);
  }
  .dl-primary .dl-note {
    color: var(--color-on-primary);
    opacity: 0.72;
  }
  .dl-primary:hover {
    background: var(--color-primary-strong);
    border-color: var(--color-primary-strong);
  }

  .shot {
    margin: 0;
  }
  .shot img {
    display: block;
    width: 100%;
    height: auto;
    border: 1px solid var(--color-border);
    border-radius: 4px;
    background: var(--color-surface-sunken);
    transition: transform 700ms cubic-bezier(.25,1,.5,1), border-color 200ms;
  }
  .shot:hover img {
    transform: scale(1.008);
    border-color: var(--color-border-strong);
  }
  .shot figcaption {
    margin-top: 10px;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.06em;
    color: var(--color-text-muted);
  }

  /* ---------- 分节 ---------- */
  .prints,
  .steps,
  .caps {
    padding: 64px 0;
    border-top: 1px solid var(--color-border-weak);
  }
  .section-head {
    display: flex;
    align-items: baseline;
    gap: 16px;
    margin-bottom: 36px;
  }
  .section-no {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.14em;
    color: var(--color-primary);
  }
  h2 {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .print-grid {
    display: grid;
    grid-template-columns: 1.2fr 1fr 1fr;
    gap: 16px;
    align-items: start;
  }
  .print-card {
    margin: 0;
    min-width: 0;
  }
  .print-frame {
    height: 340px;
    overflow: hidden;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border);
    border-radius: 4px;
    transition: border-color 200ms;
  }
  .print-frame img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
    object-position: top center;
    transition: transform 700ms cubic-bezier(.25,1,.5,1);
  }
  .print-card:hover .print-frame {
    border-color: var(--color-border-strong);
  }
  .print-card:hover img {
    transform: scale(1.008);
  }
  .print-card figcaption {
    display: flex;
    flex-direction: column;
    gap: 3px;
    margin-top: 10px;
    font-size: 11px;
    color: var(--color-text-secondary);
  }
  .print-card figcaption span:first-child {
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.06em;
    color: var(--color-primary);
  }

  .step-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 28px;
  }
  .step-list li {
    padding-top: 18px;
    border-top: 1px solid var(--color-border);
  }
  .step-no {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.12em;
    color: var(--color-text-muted);
  }
  h3 {
    margin: 8px 0 8px;
    font-size: 16px;
    font-weight: 600;
  }
  .step-list p,
  .cap-card p {
    margin: 0;
    font-size: 13.5px;
    color: var(--color-text-secondary);
  }

  .cap-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
  }
  .cap-card {
    padding: 22px 20px 24px;
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: 4px;
  }
  .cap-k {
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--color-primary);
  }
  .cap-card h3 {
    margin: 12px 0 8px;
  }

  /* ---------- 收尾 ---------- */
  .cta {
    padding: 72px 0;
    border-top: 1px solid var(--color-border-weak);
  }
  .cta-inner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 28px;
    flex-wrap: wrap;
  }
  .cta-line {
    margin: 0;
    font-size: clamp(20px, 2.4vw, 28px);
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .cta-actions {
    display: flex;
    align-items: center;
    gap: 18px;
    flex-wrap: wrap;
  }
  .ghost {
    font-size: 13px;
    color: var(--color-text-secondary);
    text-decoration: none;
    border-bottom: 1px solid var(--color-border-strong);
    padding-bottom: 2px;
  }
  .ghost:hover {
    color: var(--color-text);
    border-color: var(--color-text-secondary);
  }

  /* ---------- 页脚 ---------- */
  .footer {
    padding: 26px 0 40px;
    border-top: 1px solid var(--color-border-weak);
  }
  .footer-inner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    flex-wrap: wrap;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.06em;
    color: var(--color-text-muted);
  }
  .footer nav {
    display: flex;
    gap: 18px;
  }
  .footer a {
    color: var(--color-text-muted);
    text-decoration: none;
  }
  .footer a:hover {
    color: var(--color-text);
  }

  /* ---------- 响应式 ---------- */
  @media (max-width: 900px) {
    .hero {
      padding: 56px 0 48px;
    }
    .hero-grid {
      grid-template-columns: 1fr;
      gap: 40px;
    }
    .shot {
      order: -1;
    }
    .print-grid {
      grid-template-columns: 1fr;
      gap: 28px;
    }
    .print-frame {
      height: min(110vw, 520px);
    }
    .step-list,
    .cap-grid {
      grid-template-columns: 1fr;
    }
    .prints,
    .steps,
    .caps {
      padding: 48px 0;
    }
    .nav-links {
      display: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .dl,
    .ghost,
    .shot img,
    .print-frame img {
      transition: none;
    }
  }
</style>
