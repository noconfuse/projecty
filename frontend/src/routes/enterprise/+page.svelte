<!--
  Projecty 企业版介绍页（/enterprise）。

  定位：社区版购买门「了解企业版」的落地页。只讲两件事——企业版比社区版多什么、
  授权怎么获得。承接不写价格、不写联系方式（内部文档 PRODUCT.md：报价联系获取、
  页面不写价格数字；且仓库没有公开邮箱/公众号链接）。要授权的人走仓库 README 的
  授权章节或 GitHub issue。

  视觉沿用 /assistant 的轻量打印纸语言：固定暗色 + mono 编号 + 分节线 + 琥珀信号色，
  不复刻孔阵/打字动效。内容严格对齐后端 capabilities 的四项企业能力，不编造功能。
-->
<script lang="ts">
  import { onMount } from 'svelte';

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
    return () => animations.forEach((a) => a.cancel());
  });

  const REPO = 'https://github.com/noconfuse/projecty';
  const LICENSE = `${REPO}/blob/main/LICENSE-ENTERPRISE`;

  // 与后端 /system/capabilities 的四项企业能力一一对应，不增不减。
  const features = [
    {
      k: 'EGRESS',
      title: '出站管控与审计',
      body: '代理层按白名单判定每一次外部访问，默认拒绝、命中即留痕；敏感片段外发直接拦下并中断本轮。事件落盘并上报，网页端可查。',
    },
    {
      k: 'RISK DESK',
      title: '风险处置台',
      body: '按 Agent 与 API Key 聚合风险，不让你翻原始链路。看到哪把 Key 在出问题，就地在处置台撤销，不用去改配置。',
    },
    {
      k: 'TRACE',
      title: '执行链路回放',
      body: '把一轮 agent 执行串成可回放的链路：谁、什么时间、走了哪些步骤、命中什么规则。事后能复盘，不是只留一句结果。',
    },
    {
      k: 'RULES',
      title: '风险规则与异常检测',
      body: 'H1–H25 风险定级与 A1–A15 时序异常检测，在企业版构建里才编译进来。社区版不含这些判定逻辑，界面也看不到规则入口。',
    },
  ];

  const facts = [
    { k: '01', t: '同仓维护', d: '社区版与企业版同一套代码，用 enterprise feature 区分构建产物。' },
    { k: '02', t: '社区版不含企业代码', d: '社区版二进制不包含企业判定逻辑，也没有运行时开关可以打开。' },
    { k: '03', t: '专有许可', d: '企业代码为专有许可，需单独商业授权；社区代码为 AGPL-3.0 或商业许可。' },
  ];
</script>

<svelte:head>
  <title>Projecty 企业版 · 给 AI 协作加一层治理</title>
  <meta
    name="description"
    content="Projecty 企业版在社区版之上提供出站管控、风险处置台、执行链路回放与风险规则检测。企业代码专有许可，需商业授权。"
  />
</svelte:head>

<main class="ee-page" bind:this={page}>
  <header class="nav">
    <div class="nav-inner">
      <a href="/landing" class="brand">Projecty</a>
      <nav class="nav-links" aria-label="主导航">
        <a href="#features">能力</a>
        <a href="#boundary">边界</a>
        <a href="#license">授权</a>
      </nav>
      <a href="/landing" class="nav-cta">返回首页</a>
    </div>
  </header>

  <section class="hero">
    <div class="wrap hero-inner">
      <p class="kicker" data-enter>PROJECTY · ENTERPRISE</p>
      <h1 data-enter>让 AI 协作<br />跑在可控的边界里</h1>
      <p class="lede" data-enter>
        社区版把人和 agent 放进同一个项目里同轨工作。企业版在这之上加一层治理：
        agent 访问了什么、哪把 Key 有风险、一轮任务走过哪些步骤，都能看见、能处置。
      </p>
      <div class="hero-actions" data-enter>
        <a class="primary" href="#features">看看多了什么</a>
        <a class="ghost" href="#license">授权方式</a>
      </div>
    </div>
  </section>

  <section id="features" class="features">
    <div class="wrap">
      <div class="section-head" data-enter>
        <span class="section-no">01</span>
        <h2>社区版之上，多出来的四件事</h2>
      </div>
      <div class="cap-grid">
        {#each features as f, i (f.k)}
          <article class="cap-card" data-enter>
            <div class="cap-top">
              <span class="cap-k">{f.k}</span>
              <span class="cap-no">0{i + 1}</span>
            </div>
            <h3>{f.title}</h3>
            <p>{f.body}</p>
          </article>
        {/each}
      </div>
    </div>
  </section>

  <section id="boundary" class="boundary">
    <div class="wrap">
      <div class="section-head" data-enter>
        <span class="section-no">02</span>
        <h2>边界说清楚</h2>
      </div>
      <ul class="fact-list">
        {#each facts as f (f.k)}
          <li data-enter>
            <span class="fact-no">{f.k}</span>
            <div>
              <h3>{f.t}</h3>
              <p>{f.d}</p>
            </div>
          </li>
        {/each}
      </ul>
    </div>
  </section>

  <section id="license" class="cta">
    <div class="wrap cta-inner">
      <div>
        <p class="cta-kicker">授权</p>
        <p class="cta-line">社区版开源可用。企业版需单独商业授权。</p>
        <p class="cta-note">授权范围与条款见企业许可全文；具体报价与开通请在仓库发起 issue 或联系维护者。</p>
      </div>
      <div class="cta-actions">
        <a class="primary" href={REPO} target="_blank" rel="noopener noreferrer">前往仓库</a>
        <a class="ghost" href={LICENSE} target="_blank" rel="noopener noreferrer">阅读企业许可</a>
      </div>
    </div>
  </section>

  <footer class="footer">
    <div class="wrap footer-inner">
      <span>Projecty · 社区版 AGPL-3.0 / 企业版专有许可</span>
      <nav aria-label="相关链接">
        <a href={REPO} target="_blank" rel="noopener noreferrer">源码</a>
        <a href="/assistant">助手</a>
        <a href="/landing">返回首页</a>
      </nav>
    </div>
  </footer>
</main>

<style>
  /* 固定暗色：营销页不跟随应用主题开关。令牌与 /assistant 一致。 */
  .ee-page {
    --wrap: 1120px;
    color-scheme: dark;
    --color-bg: #101418;
    --color-surface: #171c23;
    --color-surface-raised: #1d232b;
    --color-border: #2b323c;
    --color-border-strong: #3a424e;
    --color-border-weak: #232931;
    --color-text: #ece7d8;
    --color-text-secondary: #c9c4b4;
    --color-text-muted: #91938a;
    --color-primary: #e9a13b;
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
    padding: 92px 0 84px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .kicker {
    margin: 0 0 20px;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.18em;
    color: var(--color-primary);
  }
  h1 {
    margin: 0 0 24px;
    max-width: 18ch;
    font-size: clamp(38px, 5.2vw, 62px);
    font-weight: 600;
    line-height: 1.14;
    letter-spacing: -0.02em;
  }
  .lede {
    margin: 0;
    max-width: 62ch;
    font-size: clamp(15px, 1.5vw, 17px);
    color: var(--color-text-secondary);
  }
  .hero-actions {
    display: flex;
    gap: 20px;
    align-items: center;
    flex-wrap: wrap;
    margin-top: 32px;
  }
  .primary {
    display: inline-block;
    font-size: 14px;
    color: var(--color-on-primary);
    background: var(--color-primary);
    padding: 10px 18px;
    border-radius: 3px;
    text-decoration: none;
    font-weight: 600;
  }
  .primary:hover {
    background: #f2b45c;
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

  /* ---------- 分节 ---------- */
  .features,
  .boundary {
    padding: 76px 0;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .section-head {
    display: flex;
    align-items: baseline;
    gap: 18px;
    margin-bottom: 36px;
  }
  .section-no {
    font-family: var(--font-mono);
    font-size: 12px;
    letter-spacing: 0.12em;
    color: var(--color-primary);
  }
  h2 {
    margin: 0;
    font-size: clamp(22px, 2.6vw, 30px);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  /* ---------- 能力卡 ---------- */
  .cap-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;
  }
  .cap-card {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: 4px;
    padding: 24px 26px 26px;
  }
  .cap-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .cap-k {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.14em;
    color: var(--color-primary);
  }
  .cap-no {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--color-text-muted);
  }
  .cap-card h3 {
    margin: 16px 0 8px;
    font-size: 19px;
    font-weight: 600;
  }
  .cap-card p {
    margin: 0;
    color: var(--color-text-secondary);
    font-size: 14px;
  }

  /* ---------- 边界清单 ---------- */
  .fact-list {
    list-style: none;
    margin: 0;
    padding: 0;
    border-top: 1px solid var(--color-border-weak);
  }
  .fact-list li {
    display: flex;
    gap: 28px;
    padding: 22px 0;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .fact-no {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--color-primary);
    flex: 0 0 28px;
  }
  .fact-list h3 {
    margin: 0 0 6px;
    font-size: 16px;
    font-weight: 600;
  }
  .fact-list p {
    margin: 0;
    color: var(--color-text-secondary);
    font-size: 14px;
  }

  /* ---------- 收尾 ---------- */
  .cta {
    padding: 72px 0;
  }
  .cta-inner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 28px;
    flex-wrap: wrap;
  }
  .cta-kicker {
    margin: 0 0 12px;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.18em;
    color: var(--color-primary);
  }
  .cta-line {
    margin: 0;
    font-size: clamp(20px, 2.4vw, 28px);
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .cta-note {
    margin: 12px 0 0;
    color: var(--color-text-muted);
    font-size: 13px;
    max-width: 60ch;
  }
  .cta-actions {
    display: flex;
    align-items: center;
    gap: 18px;
    flex-wrap: wrap;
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
      padding: 64px 0 56px;
    }
    .cap-grid {
      grid-template-columns: 1fr;
    }
    .nav-links {
      display: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    [data-enter] {
      opacity: 1 !important;
      transform: none !important;
    }
  }
</style>
