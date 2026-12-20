<!--
  文档能力页 · 2026-11-10 重构(用户拍板 B 方案:保留页面,降格为功能详情页)。
  定位:朴捷「产品能力」下的功能详情页,回答「文档怎么参与一次交付」。
  ⚠️ 不是第二个产品首页:无纸卡 hero、无主 slogan、无 CARD/REL/LOOP 编号体系、
     无双 CTA、无商务联系方式;标题走系统字体,避开 PJ Display 子集约束。
  六段骨架:00 上下文条 / 01 文档在哪 / 02 写与改 / 03 约束执行 / 04 能力边界 / 05 出口。
  主体证据 = 产品实拍(static/screenshots/docs-*.png,取手册公开页已在用的演示数据,
     无新增隐私暴露);关键链路用一条极简流程示意,不画假 UI、不叠假面板文字。
  口径单一事实源:docs/manual/05-wiki.md、docs/15-文档任务关联与变更感知设计.md、代码。
     不自造功能名(「项目动态」不是模块)、不写内部术语、不把文档驱动写成时间顺序。
  与 landing 共享:纸张基底($lib/landing/paper.css)、入场/滚动动效($lib/landing/motion.ts)。
     不共享:hero 纸卡、CARD 编号、尾卡 CTA;导航里「文档」不再是平级项。
  ⚠️ 页面自撰可见文字 ≤120 字(含标题、说明、链路、图注;规格表按结构化数据另计,
     产品实拍截图内的 UI 文字不计)。改文案时先数一遍。
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { session } from '$lib/features/auth/session.svelte';
  import BrandMark from '$lib/components/BrandMark.svelte';
  import { initPaperMotion } from '$lib/landing/motion';
  import '$lib/landing/paper.css';

  let navScrolled = $state(false);

  onMount(() => {
    const root = document.querySelector<HTMLElement>('.landing');
    if (!root) return;
    return initPaperMotion(root, (scrolled) => (navScrolled = scrolled));
  });
</script>

<svelte:head>
  <title>文档与执行 — 朴捷产品能力</title>
  <meta
    name="description"
    content="朴捷的文档挂在任务上：交接单、评审意见写在项目文档里，进评审按文档举证放行；文档改动写进任务活动流并通知相关人。多人协同编辑、版本回滚、行内批注。"
  />
  <meta property="og:type" content="website" />
  <meta property="og:site_name" content="朴捷" />
  <meta property="og:title" content="文档与执行 — 朴捷产品能力" />
  <meta
    property="og:description"
    content="文档挂在执行上：任务关联、评审举证、变更通知，以及多人协同、版本回滚与行内批注。"
  />
  <meta name="twitter:card" content="summary_large_image" />
  <!-- 与 landing 同一约定:没配 VITE_SITE_URL 就不输出绝对地址(产物会进用户离线包)。 -->
  {#if import.meta.env.VITE_SITE_URL}
    <link rel="canonical" href={`${import.meta.env.VITE_SITE_URL}/docs`} />
    <meta property="og:url" content={`${import.meta.env.VITE_SITE_URL}/docs`} />
    <meta property="og:image" content={`${import.meta.env.VITE_SITE_URL}/screenshots/docs-02-editor.png`} />
  {/if}
</svelte:head>

<main class="landing docs-page">
  <div class="grain" aria-hidden="true"></div>

  <header class="nav" class:scrolled={navScrolled}>
    <div class="nav-inner">
      <a href="/landing" class="brand"><BrandMark size={28} /></a>
      <nav class="nav-links" aria-label="主导航">
        <a href="/landing#capabilities">产品能力</a>
        <a href="/landing#philosophy">产品约定</a>
        <a href="/manual">使用手册</a>
      </nav>
      <div class="nav-cta">
        {#if session.accessToken}
          <a href="/dashboard" class="btn btn-primary">进入工作台</a>
        {:else}
          <a href="/login" class="btn btn-primary">登录</a>
        {/if}
      </div>
    </div>
  </header>

  <!-- 00 上下文条:只回答「我在哪 / 这页讲什么 / 去哪儿」,不用首页仪式。 -->
  <section class="ctx">
    <div class="page-wrap ctx-inner">
      <nav class="crumb" aria-label="面包屑" data-enter>
        <a href="/landing#capabilities">产品能力</a>
        <span class="crumb-sep" aria-hidden="true">›</span>
        <span aria-current="page">文档</span>
      </nav>
      <h1 data-enter data-delay="120">文档与执行</h1>
      <a class="ctx-link" href="/manual/wiki" data-enter data-delay="220"
        >读手册 · 文档章 <span aria-hidden="true">→</span></a
      >
    </div>
  </section>

  <!-- 01 文档在哪:组织/项目两种归属,权限跟着角色。 -->
  <section class="blk" id="where">
    <div class="page-wrap">
      <div class="blk-head" data-reveal>
        <span class="blk-no">01</span>
        <h2>文档在哪</h2>
        <p>组织、项目各有目录，权限随角色。</p>
      </div>
      <div class="shots two" data-reveal>
        <figure class="shot">
          <img
            src="/screenshots/docs-01-tree.png"
            width="900"
            height="583"
            alt="产品实拍：知识库首页，左侧是组织与个人、部门、项目的文档目录树，右侧是最近更新与我改过的文档"
          />
          <figcaption>目录树 · 实拍</figcaption>
        </figure>
        <figure class="shot">
          <img
            src="/screenshots/docs-01-project.png"
            width="900"
            height="517"
            alt="产品实拍：项目导航下的文档 tab，列出项目文档与新建文档入口"
          />
          <figcaption>项目文档 · 实拍</figcaption>
        </figure>
      </div>
    </div>
  </section>

  <!-- 02 写与改:协同、版本、批注都在同一篇文档里。 -->
  <section class="blk" id="write">
    <div class="page-wrap">
      <div class="blk-head" data-reveal>
        <span class="blk-no">02</span>
        <h2>写与改</h2>
        <p>多人同写、版本可回退、批注钉原文。</p>
      </div>
      <div class="shots two" data-reveal>
        <figure class="shot">
          <img
            src="/screenshots/docs-02-editor.png"
            width="900"
            height="683"
            alt="产品实拍：项目文档编辑器，顶部显示文档版本、最后保存时间与已连接协作状态"
          />
          <figcaption>编辑器 · 实拍</figcaption>
        </figure>
        <figure class="shot">
          <img
            src="/screenshots/docs-02-collab.png"
            width="1080"
            height="675"
            alt="产品实拍：协同编辑中的文档，可见另一位成员的光标标签，左侧目录里是一组交接单"
          />
          <figcaption>协同光标 · 实拍</figcaption>
        </figure>
      </div>
    </div>
  </section>

  <!-- 03 约束执行:本页最独特的一段,链路示意 + 两张实拍。 -->
  <section class="blk" id="execute">
    <div class="page-wrap">
      <div class="blk-head" data-reveal>
        <span class="blk-no">03</span>
        <h2>约束执行</h2>
      </div>
      <div class="chain" data-reveal aria-label="流程示意：挂任务、凭证过闸、变更通知">
        <span>挂任务</span><i aria-hidden="true">→</i>
        <span>凭证过闸</span><i aria-hidden="true">→</i>
        <span>变更通知</span>
        <em>流程示意</em>
      </div>
      <div class="shots two" data-reveal>
        <figure class="shot">
          <img
            src="/screenshots/docs-03-task.png"
            width="900"
            height="783"
            alt="产品实拍：任务详情，含关联文档区块与下方活动流里的变更记录"
          />
          <figcaption>任务详情 · 实拍</figcaption>
        </figure>
        <figure class="shot">
          <img
            src="/screenshots/docs-03-gate.png"
            width="700"
            height="380"
            alt="产品实拍：流转被拦截的弹窗，提示任务还没有交接单，需先写清交付内容才能切到评审中"
          />
          <figcaption>交接单拦截 · 实拍</figcaption>
        </figure>
      </div>
    </div>
  </section>

  <!-- 04 能力边界:结构化规格,替代散落的注解文字。口径见手册 06 章。 -->
  <section class="blk" id="limits">
    <div class="page-wrap">
      <div class="blk-head" data-reveal>
        <span class="blk-no">04</span>
        <h2>能力边界</h2>
      </div>
      <dl class="spec" data-reveal>
        <div><dt>权限</dt><dd>个人 · 部门 · 项目</dd></div>
        <div><dt>协同</dt><dd>实时合并 · 断线续写</dd></div>
        <div><dt>版本</dt><dd>快照 · 回滚 · 逐行变更 · 导出 .md</dd></div>
        <div><dt>批注</dt><dd>锚定原文 · 作者或写权限可解决</dd></div>
        <div><dt>附件</dt><dd>图片 10 MB · 文件 50 MB</dd></div>
        <div><dt>只读</dt><dd>随版本发布的手册</dd></div>
      </dl>
    </div>
  </section>

  <!-- 05 出口:不召唤、不商务,只给两个去处。 -->
  <section class="out">
    <div class="page-wrap out-inner" data-reveal>
      <a href={session.accessToken ? '/dashboard' : '/login'} class="btn btn-primary btn-lg">进工作台</a>
      <a href="/manual/wiki" class="out-link">读手册 · 文档章 <span aria-hidden="true">→</span></a>
    </div>
  </section>
</main>

<style>
  .docs-page {
    padding-bottom: 96px;
  }
  .page-wrap {
    max-width: 1120px;
    margin: 0 auto;
    padding: 0 40px;
  }

  /* 00 上下文条:无纸卡、无大字、桌面首屏连同导航 ≤320px。 */
  .ctx {
    padding: 76px 0 40px;
    border-bottom: 1px solid var(--color-border);
  }
  .ctx-inner {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 16px;
  }
  .crumb {
    display: flex;
    align-items: center;
    gap: 10px;
    font: 12px/1.4 var(--font-mono, ui-monospace, monospace);
    color: var(--color-text-muted);
    letter-spacing: 0.06em;
  }
  .crumb a {
    color: var(--color-text-secondary);
    text-decoration: none;
  }
  .crumb a:hover {
    color: var(--color-primary);
  }
  .crumb-sep {
    color: var(--color-border-strong);
  }
  h1 {
    margin: 0;
    font-family: var(--font-ui);
    font-size: clamp(28px, 3.4vw, 40px);
    font-weight: 500;
    letter-spacing: 0.01em;
    color: var(--color-text);
  }
  .ctx-link {
    font-size: 13px;
    color: var(--color-primary);
    text-decoration: none;
    border-bottom: 1px solid transparent;
  }
  .ctx-link:hover {
    border-bottom-color: var(--color-primary);
  }

  /* 区块:细线分隔 + 等宽序号,不用 CARD/REL/LOOP 那套营销编号。 */
  .blk {
    padding: 68px 0 12px;
  }
  .blk + .blk {
    margin-top: 56px;
    border-top: 1px solid var(--color-border-weak);
  }
  .blk-head {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 16px;
    margin-bottom: 28px;
  }
  .blk-no {
    font: 12px/1 var(--font-mono, ui-monospace, monospace);
    color: var(--color-primary);
    letter-spacing: 0.1em;
  }
  .blk-head h2 {
    margin: 0;
    font-family: var(--font-ui);
    font-size: 22px;
    font-weight: 500;
    color: var(--color-text);
  }
  .blk-head p {
    margin: 0;
    font-size: 14px;
    color: var(--color-text-muted);
  }

  /* 实拍证据:只加一层边框与一条极短图注,不叠假 UI 文字。 */
  .shots {
    display: grid;
    align-items: start;
    gap: 20px;
  }
  .shots.two {
    grid-template-columns: 1fr 1fr;
  }
  .shot {
    margin: 0;
    border: 1px solid var(--color-border);
    border-radius: 8px;
    overflow: hidden;
    background: var(--color-surface);
  }
  .shot img {
    display: block;
    width: 100%;
    height: auto;
  }
  .shot figcaption {
    padding: 9px 12px;
    border-top: 1px solid var(--color-border-weak);
    font: 12px/1.3 var(--font-mono, ui-monospace, monospace);
    color: var(--color-text-muted);
    letter-spacing: 0.04em;
  }

  /* 链路:唯一保留的自绘元素,静态、不循环、不带假面板。 */
  .chain {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 14px;
    margin: 0 0 26px;
    padding: 16px 18px;
    border: 1px dashed var(--color-border-strong);
    border-radius: 8px;
  }
  .chain span {
    font: 13px/1.4 var(--font-mono, ui-monospace, monospace);
    color: var(--color-text);
  }
  .chain i {
    font-style: normal;
    color: var(--color-primary);
  }
  .chain em {
    margin-left: auto;
    font: 11px/1 var(--font-mono, ui-monospace, monospace);
    font-style: normal;
    color: var(--color-text-muted);
  }

  /* 规格表:查阅型内容,与叙述文字分开计。 */
  .spec {
    margin: 0;
    border-top: 1px solid var(--color-border);
  }
  .spec > div {
    display: grid;
    grid-template-columns: 140px 1fr;
    gap: 20px;
    padding: 13px 0;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .spec dt {
    font: 12px/1.5 var(--font-mono, ui-monospace, monospace);
    color: var(--color-primary);
    letter-spacing: 0.06em;
  }
  .spec dd {
    margin: 0;
    font-size: 14px;
    color: var(--color-text-secondary);
  }

  .out {
    margin-top: 72px;
    padding-top: 40px;
    border-top: 2px dashed var(--color-border);
  }
  .out-inner {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 28px;
  }
  .out-link {
    font-size: 13px;
    color: var(--color-text-secondary);
    text-decoration: none;
  }
  .out-link:hover {
    color: var(--color-primary);
  }

  @media (max-width: 900px) {
    .page-wrap {
      padding: 0 28px;
    }
    .shots.two {
      grid-template-columns: 1fr;
    }
    .ctx {
      padding-top: 68px;
    }
  }
  @media (max-width: 480px) {
    .page-wrap {
      padding: 0 20px;
    }
    .blk {
      padding-top: 48px;
    }
    .blk + .blk {
      margin-top: 40px;
    }
    .blk-head {
      gap: 10px;
    }
    .blk-head h2 {
      font-size: 20px;
    }
    .blk-head p {
      flex-basis: 100%;
    }
    .spec > div {
      grid-template-columns: 88px 1fr;
      gap: 12px;
    }
    .chain {
      gap: 10px;
    }
    .chain em {
      flex-basis: 100%;
      margin-left: 0;
    }
  }
</style>
