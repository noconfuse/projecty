<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { fade } from 'svelte/transition';
  import { getWikiHome, type WikiHomeDoc, type WikiHomePayload } from '$lib/api/wikis';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import type { IconName } from '$lib/components/icons/Icon.svelte';

  /*
   * 知识库首页 —— 点顶部导航栏的「知识库」进入（`/wiki`，没有 `wikiId`）。
   * 侧栏树的选中态由 `page.params.wikiId` 派生（`WikiTreeNav.currentWikiId`），
   * 首页没有这个参数，所以侧栏天然不亮。
   *
   * ⚠️ 这一页**只做展示**，三个输入类能力都被用户否掉了，别再加回来：
   *    ① 问答框（2026-10-02 决定不做内置问答，后端要大模型+SSE+检索质量，成本不划算）
   *    ② 搜索框（顶栏 `SearchPalette` 已有全局搜索，且它**已经覆盖 wiki**
   *       —— `SearchPalette.svelte:41` 调 `searchWikis`，页面里再放一个是重复建设）
   *    ③ 新建文档入口：文档的浏览、新建、删除、移动、目录管理全在左侧侧栏树里
   *       （新建入口 = 个人/部门/项目分组行的 ＋、目录行的 ＋）。首页放一个「新建文档」
   *       还有个说不清的问题：**建到哪个 scope / 哪个目录**? 侧栏的 ＋ 是分组/目录级的，
   *       天然没这个歧义。文档模板入口同理，挂在编辑器页（`DocTemplatePicker.svelte`）。
   *
   * ⚠️ 手册**整批不进首页**（用户 2026-10-08 决定，后端 `home` 已用 SQL 过滤
   *    `builtin_key` 非空的行）。要看手册走侧栏那个独立分组。
   *
   * ── 2026-10-20 重写：仪表盘 → 内容门面 ────────────────────────────────
   * 旧版是 hero + 三张卡片面板（最近更新/为你推荐/我改过的），数据层是三趟
   * `listWikis` 前端内存聚合（服务端无分页、逐行查权限，库大必慢），卡片挤在
   * 页面中上部、信息密度低。用户原话「总觉得很 low」，要**偏沉浸式、去卡片**。
   *
   * 现结构（一次 `GET /wikis/home` 取回九分组，权限口径与搜索一致，后端逐条过滤）：
   *   masthead   页面名 + 一句定位
   *   hero       精选放映：候选池 = 新授权 > 近 7 天新增 > 最近更新（用户拍板），
   *              WAAPI 交叉淡入轮换（6s），hover/focus 暂停，圆点可手切
   *   信号条     「新授权」横带：谁把哪篇/哪个目录授权给了我（granted 组）
   *   功能条     「玩转知识库」单行紧凑轮播：授权 / @提及 / 任务关联 / 附件 / 批注，
   *              纯 CSS 模拟界面动效（不用 GIF 素材）——DOM 里只有当前帧（{#key}），
   *              动画随重建起跑；轮播 4.8s，hover/focus 暂停，点进度小条定播
   *   分节流     和你相关的纵向节：提到我 → 待我评审 → 我的任务 → 我负责的项目
   *              → 我创建 → 我改过 → 最近更新 → 部门动态。**空组不渲染该节**。
   * 视觉守 DESIGN.md：碳面阶梯 + 琥珀单一信号色（mono 只承载档案编号 KB 01…），
   * 撕纸缝/发丝线分隔、无卡片无投影无渐变；动效三约定抄 `lib/landing/motion.ts`
   * （WAAPI + IntersectionObserver，prefers-reduced-motion 直接 return）。
   *
   * ⚠️ 「近 7 天新增」没有独立后端分组，是前端从 `recent` 里按 `created_at` 派生的
   *    —— 新建的文档 `last_modified_at ≈ created_at`，必然落在 recent 里，不漏。
   */

  /** 「近 7 天新增」的时间窗 */
  const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
  /** hero 放映自动轮换间隔 */
  const ROTATE_MS = 6000;
  /** hero 候选池上限 */
  const HERO_LIMIT = 5;
  /** 功能卡带轮播间隔（CSS 动画周期经 style:--fms 同源注入，别出现第二个数字） */
  const FEATURE_MS = 4800;

  type HeroSlide = {
    doc: WikiHomeDoc;
    /** 放映角标：这篇凭什么进 hero */
    signal: string;
  };

  type SectionDef = {
    key: Exclude<keyof WikiHomePayload, 'granted'>;
    title: string;
    note: string;
    icon: IconName;
  };

  /** 分节顺序 = 人身相关性递减（用户拍板的八类信号 + 最近更新兜底） */
  const SECTION_DEFS: SectionDef[] = [
    { key: 'mentioned', title: '提到了你', note: '别人写的文档，正文 @ 到了你', icon: 'users' },
    { key: 'review_tasks', title: '待你评审', note: '待评审任务关联的文档', icon: 'eye' },
    { key: 'my_tasks', title: '你的任务', note: '进行中任务关联的文档', icon: 'tasks' },
    { key: 'managed_project', title: '你负责的项目', note: '项目里的文档', icon: 'projects' },
    { key: 'created', title: '你创建的', note: '由你发起', icon: 'doc' },
    { key: 'edited', title: '你改过的', note: '最后编辑是你', icon: 'pencil' },
    { key: 'recent', title: '最近更新', note: '全库可见范围', icon: 'history' },
    { key: 'dept', title: '部门动态', note: '你所在部门的文档', icon: 'departments' },
  ];

  /**
   * 功能卡带五项（用户拍板 2026-10-20：授权 / @提及 / 任务关联 / 附件 / 批注）。
   * 演示是纯 CSS 模拟的界面动效，不引用任何 GIF/图片素材；
   * 每项动画的「终态」同时就是非激活卡的静态构图（动画只挂在 .fcard-active 下）。
   */
  const FEATURES = [
    { key: 'grant', title: '授权与权限', line: '按文档、目录分级授权' },
    { key: 'mention', title: '@提及', line: '@ 同事，他的首页立刻收到' },
    { key: 'link', title: '任务关联', line: '挂到任务与项目，一键跳回' },
    { key: 'attach', title: '附件预览', line: '图片、PDF、Office、音视频直接看' },
    { key: 'note', title: '批注', line: '圈选段落，讨论留在现场' },
  ] as const;

  let payload = $state<WikiHomePayload | null>(null);
  let loading = $state(true);
  let failed = $state(false);

  /** 放映当前帧下标 / hover·focus 暂停 / 系统减少动效 */
  let activeIdx = $state(0);
  let heroPaused = $state(false);
  let reducedMotion = $state(false);

  /** 功能卡带：当前演示第几项 / hover·focus 暂停 */
  let activeFeature = $state(0);
  let featurePaused = $state(false);

  let rootEl = $state<HTMLElement>();

  async function load() {
    loading = true;
    failed = false;
    try {
      const res = await getWikiHome();
      payload = res.data;
    } catch (e) {
      failed = true;
      console.error('[wikiHome] 知识库首页加载失败', e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    void load();
  });

  /**
   * hero 候选池 = 新授权 > 近 7 天新增 > 最近更新（按文档去重，先到先得）。
   * granted 组的排序键是**授权时间**（granted_at），其余组是按修改时间，不混排。
   */
  const heroPool = $derived.by((): HeroSlide[] => {
    if (!payload) return [];
    const pool: HeroSlide[] = [];
    const seen = new Set<string>();
    const push = (doc: WikiHomeDoc, signal: string) => {
      if (seen.has(doc.wiki_id) || pool.length >= HERO_LIMIT) return;
      seen.add(doc.wiki_id);
      pool.push({ doc, signal });
    };
    for (const d of payload.granted) push(d, '新授权给你');
    const freshCut = Date.now() - WEEK_MS;
    for (const d of payload.recent) {
      if (new Date(d.created_at).getTime() > freshCut) push(d, '近 7 天新增');
    }
    for (const d of payload.recent) push(d, '最近更新');
    return pool;
  });

  /** 新授权信号条（granted 组的完整形态，最多 4 条；hero 是它的宣传位，这里给全量） */
  const grantStrip = $derived(payload?.granted.slice(0, 4) ?? []);

  /** 非空分节（空组不渲染；编号 KB 01… 按渲染顺序现编，不留空号） */
  const sections = $derived.by(() => {
    const p = payload;
    if (!p) return [];
    return SECTION_DEFS.map((def) => ({ ...def, docs: p[def.key] })).filter((s) => s.docs.length > 0);
  });

  /** 整页空（新账号 / 什么都还没有） */
  const allEmpty = $derived(!!payload && heroPool.length === 0 && grantStrip.length === 0 && sections.length === 0);

  // ── 放映轮换：自动 6s，hover/focus 暂停；reduced-motion 不转（停在第一帧）──
  $effect(() => {
    const n = heroPool.length;
    if (n <= 1 || reducedMotion) return;
    const timer = setInterval(() => {
      if (!heroPaused) activeIdx = (activeIdx + 1) % n;
    }, ROTATE_MS);
    return () => clearInterval(timer);
  });

  // ── 功能卡带轮播：轮流「活」一张；reduced-motion 不转（循环动画另有 CSS media 兜底）──
  $effect(() => {
    if (reducedMotion) return;
    const timer = setInterval(() => {
      if (!featurePaused) activeFeature = (activeFeature + 1) % FEATURES.length;
    }, FEATURE_MS);
    return () => clearInterval(timer);
  });

  // ── 入场/滚动动效：数据渲染完再扫 DOM（payload 是异步到的）──
  $effect(() => {
    const root = rootEl;
    if (!payload || !root) return;
    let cleanup: (() => void) | undefined;
    void tick().then(() => {
      cleanup = initHomeMotion(root);
    });
    return () => cleanup?.();
  });

  /**
   * 页面内动效。三约定逐条抄 `lib/landing/motion.ts`（那里是原始出处，注释更全）：
   *   ① WAAPI + fill:'backwards'/'both'，不用 CSS 类门控（反转过渡会吃掉时长）；
   *   ② prefers-reduced-motion 直接 return，元素保持默认可见态；
   *   ③ 没有任何「隐藏态」CSS 规则 —— 动效没跑，页面照常显示。
   * 不能复用 initPaperMotion 的原因：它的「跳过兜底」监听 window scroll，
   * 而 app 布局的滚动容器是内部 div —— 这里用 capture 阶段监听，后代滚动也能收到。
   */
  function initHomeMotion(root: HTMLElement): () => void {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return () => {};
    const FROM: Keyframe = { opacity: 0, transform: 'translate3d(0, 14px, 0)' };
    const TO: Keyframe = { opacity: 1, transform: 'translate3d(0, 0, 0)' };
    const EASE = 'cubic-bezier(0.25, 1, 0.5, 1)';
    const started: Animation[] = [];
    const pending = new Map<HTMLElement, Animation>();
    let io: IntersectionObserver | null = null;
    let skipQueued = false;

    // 「跳过」兜底（End 键/拖滚动条/锚点跳转会让 IO 一次都不回调，不处理就永久 opacity:0）
    const onScroll = () => {
      if (skipQueued || pending.size === 0) return;
      skipQueued = true;
      requestAnimationFrame(() => {
        skipQueued = false;
        for (const [el, anim] of pending) {
          if (el.getBoundingClientRect().bottom < 0) {
            anim.cancel();
            pending.delete(el);
            io?.unobserve(el);
          }
        }
      });
    };
    window.addEventListener('scroll', onScroll, { passive: true, capture: true });

    try {
      root.querySelectorAll<HTMLElement>('[data-enter]').forEach((el, i) => {
        started.push(el.animate([FROM, TO], { duration: 560, delay: i * 90, easing: EASE, fill: 'backwards' }));
      });
      root.querySelectorAll<HTMLElement>('[data-reveal]').forEach((el) => {
        const anim = el.animate([FROM, TO], { duration: 560, easing: EASE, fill: 'both' });
        anim.pause();
        anim.onfinish = () => anim.cancel();
        pending.set(el, anim);
        started.push(anim);
      });
      io = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) {
              if (entry.boundingClientRect.bottom < 0) {
                pending.get(entry.target as HTMLElement)?.cancel();
                io?.unobserve(entry.target);
              }
              continue;
            }
            pending.get(entry.target as HTMLElement)?.play();
            io?.unobserve(entry.target);
          }
        },
        { rootMargin: '0px 0px -10% 0px' },
      );
      pending.forEach((_, el) => io?.observe(el));
    } catch {
      for (const anim of started) anim.cancel();
      io?.disconnect();
    }

    return () => {
      for (const anim of started) anim.cancel();
      io?.disconnect();
      window.removeEventListener('scroll', onScroll, { capture: true });
    };
  }

  function scopeLabel(doc: WikiHomeDoc) {
    return doc.scope === 'global' ? '个人' : doc.scope === 'department' ? '部门' : '项目';
  }

  /** 行右侧上下文：后端给了 context（授权人/任务/项目名）就用，否则退化为 scope 标签 */
  function rowContext(doc: WikiHomeDoc) {
    return doc.context ?? scopeLabel(doc);
  }

  /** 相对时间。口径抄 `routes/(app)/notifications/+page.svelte` 的 `timeLabel`。 */
  function timeLabel(value: string) {
    const diff = Date.now() - new Date(value).getTime();
    const minutes = Math.floor(diff / 60_000);
    if (minutes < 1) return '刚刚';
    if (minutes < 60) return `${minutes} 分钟前`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return `${hours} 小时前`;
    if (hours < 48) {
      return `昨天 ${new Date(value).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })}`;
    }
    const days = Math.floor(hours / 24);
    if (days < 30) return `${days} 天前`;
    return new Date(value).toLocaleDateString('zh-CN');
  }
</script>

<div class="wiki-home" bind:this={rootEl}>
  <!-- ── masthead：页面名 + 一句定位（克制，不抢放映的戏）── -->
  <header class="masthead" data-enter>
    <h1 class="masthead-title">知识库</h1>
    <p class="masthead-hint">团队文档、决策和沉淀都在这里</p>
  </header>

  {#if loading}
    <div class="hero-skeleton" aria-label="加载中">
      <div class="skl skl-signal"></div>
      <div class="skl skl-title"></div>
      <div class="skl skl-meta"></div>
    </div>
  {:else if failed}
    <p class="page-hint">加载失败，刷新页面重试。</p>
  {:else if allEmpty}
    <EmptyState title="还没有与你相关的文档" icon="inbox" />
  {:else}
    <!-- ── hero 精选放映：候选池 = 新授权 > 近 7 天新增 > 最近更新 ──
         不是卡片：整帧就是排版本身（角标 + 大标题 + 事实行），发丝线与上下内容分隔。 -->
    {#if heroPool.length > 0}
      <section
        class="hero"
        aria-label="精选文档"
        onmouseenter={() => (heroPaused = true)}
        onmouseleave={() => (heroPaused = false)}
        onfocusin={() => (heroPaused = true)}
        onfocusout={() => (heroPaused = false)}
      >
        <div class="stage">
          {#key activeIdx}
            {@const slide = heroPool[Math.min(activeIdx, heroPool.length - 1)]}
            <a
              class="slide"
              href={`/wiki/${slide.doc.wiki_id}`}
              transition:fade={{ duration: reducedMotion ? 0 : 460 }}
            >
              <span class="slide-top">
                <span class="slide-signal">{slide.signal}</span>
                <span class="slide-index">{String(Math.min(activeIdx, heroPool.length - 1) + 1).padStart(2, '0')} / {String(heroPool.length).padStart(2, '0')}</span>
              </span>
              <span class="slide-title">{slide.doc.title}</span>
              <span class="slide-meta">
                {#if slide.doc.context}{slide.doc.context} · {/if}{scopeLabel(slide.doc)}
                {#if slide.doc.last_modified_by_name} · {slide.doc.last_modified_by_name}{/if}
                 · {timeLabel(slide.doc.granted_at ?? slide.doc.last_modified_at)}
              </span>
            </a>
          {/key}
        </div>
        {#if heroPool.length > 1}
          <div class="dots" role="tablist" aria-label="切换放映">
            {#each heroPool as slide, i (slide.doc.wiki_id)}
              <button
                class="dot"
                class:dot-active={i === Math.min(activeIdx, heroPool.length - 1)}
                aria-label={`放映第 ${i + 1} 篇：${slide.doc.title}`}
                onclick={() => (activeIdx = i)}
              ></button>
            {/each}
          </div>
        {/if}
      </section>
    {/if}

    <!-- ── 新授权信号条：谁把哪篇/哪个目录交到了你手上 ── -->
    {#if grantStrip.length > 0}
      <section class="grants" aria-label="最新授权" data-enter>
        <div class="grants-head">
          <span class="grants-tag">SIG · 新授权</span>
          <span class="grants-note">最近交到你手上的阅读权限</span>
        </div>
        <div class="grants-list">
          {#each grantStrip as doc (doc.wiki_id)}
            <a class="grant-row" href={`/wiki/${doc.wiki_id}`} title={doc.title}>
              <span class="grant-ic"><Icon name="key" size={13} /></span>
              <span class="grant-title">{doc.title}</span>
              <span class="grant-context">{doc.context ?? '已获得阅读权限'}</span>
              <span class="grant-time">{doc.granted_at ? timeLabel(doc.granted_at) : ''}</span>
            </a>
          {/each}
        </div>
      </section>
    {/if}

    <!-- ── 功能条：纯 CSS 模拟界面讲功能（无 GIF 素材），单行紧凑轮播，点进度小条定播 ── -->
    <section
      class="features"
      aria-label="功能速览"
      data-enter
      style:--fms="{FEATURE_MS}ms"
      onmouseenter={() => (featurePaused = true)}
      onmouseleave={() => (featurePaused = false)}
      onfocusin={() => (featurePaused = true)}
      onfocusout={() => (featurePaused = false)}
    >
      <span class="features-tag">GUIDE · 玩转知识库</span>
      {#key activeFeature}
        <span class="fstage">
          <span class="fdemo fd-{FEATURES[activeFeature].key}" aria-hidden="true">
            {#if FEATURES[activeFeature].key === 'grant'}
              <i class="fm-bar w55"></i>
              <i class="fm-bar w35"></i>
              <span class="fm-pop">
                <i class="fm-ava"></i>
                <em class="fm-badge"><span class="r">可阅读</span><span class="w">可读写</span></em>
              </span>
            {:else if FEATURES[activeFeature].key === 'mention'}
              <i class="fm-bar w65"></i>
              <span class="fm-line"><i class="fm-bar w25"></i><em class="fm-chip">@祝遥</em><i class="fm-caret"></i></span>
              <i class="fm-ping"></i>
            {:else if FEATURES[activeFeature].key === 'link'}
              <i class="fm-bar w55"></i>
              <i class="fm-bar w35"></i>
              <span class="fm-task"><i class="fm-dot"></i>CSD-172</span>
            {:else if FEATURES[activeFeature].key === 'attach'}
              <span class="fm-drop">
                <em class="fm-file">IMG</em><em class="fm-file">PDF</em><em class="fm-file">XLS</em><em class="fm-file">MP4</em>
              </span>
            {:else}
              <i class="fm-bar w65"></i>
              <span class="fm-line"><i class="fm-bar w20"></i><i class="fm-hl"></i><i class="fm-bar w15"></i></span>
              <span class="fm-note"><i></i><i></i><i></i></span>
            {/if}
          </span>
          <span class="ftext">
            <span class="fcard-title">{FEATURES[activeFeature].title}</span>
            <span class="fcard-line">{FEATURES[activeFeature].line}</span>
          </span>
        </span>
      {/key}
      <span class="fdots">
        {#each FEATURES as f, i (f.key)}
          <button
            class="fdot"
            class:fdot-active={i === activeFeature}
            aria-label={f.title}
            onclick={() => (activeFeature = i)}
          ></button>
        {/each}
      </span>
    </section>

    <!-- ── 分节流：和你相关 → 全库 → 部门，空组不渲染 ── -->
    {#each sections as sec, i (sec.key)}
      <section class="stream" data-reveal>
        <div class="sec-head">
          <span class="sec-no">KB {String(i + 1).padStart(2, '0')}</span>
          <h2 class="sec-title">
            <Icon name={sec.icon} size={14} />
            {sec.title}
          </h2>
          <span class="sec-note">{sec.note}</span>
        </div>
        <div class="doc-list">
          {#each sec.docs as doc (doc.wiki_id)}
            <a class="doc-row" href={`/wiki/${doc.wiki_id}`} title={doc.title}>
              <span class="doc-title">{doc.title}</span>
              <span class="doc-context">{rowContext(doc)}</span>
              <span class="doc-time">{timeLabel(doc.last_modified_at)}</span>
            </a>
          {/each}
        </div>
      </section>
    {/each}
  {/if}
</div>

<style>
  /* ── 居中阅读列：去卡片化后不再需要 1320 的三栏宽，960 让行长可呼吸、
     放映帧的大标题也不至于拉成一行读不完。改一处全页跟着变。 */
  .wiki-home {
    --col: 960px;
    display: grid;
    justify-items: center;
  }
  .wiki-home > * {
    width: min(var(--col), 100%);
  }

  /* ── masthead ── */
  .masthead {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding-top: 4px;
  }
  .masthead-title { margin: 0; font-size: 20px; font-weight: 600; letter-spacing: -0.01em; }
  .masthead-hint { margin: 0; color: var(--color-text-muted); font-size: 12px; }

  /* ── hero 放映帧：上下发丝线夹出一块「放映区」，帧本身无底色无边框 ── */
  .hero {
    margin-top: 20px;
    padding: 28px 0 18px;
    border-top: 1px solid var(--color-border-weak);
    border-bottom: 1px solid var(--color-border-weak);
  }
  /* 同格堆叠：进/出两帧占同一 grid cell，帧高取两者较大值，轮换不跳版 */
  .stage { display: grid; }
  .slide {
    grid-area: 1 / 1;
    display: grid;
    gap: 10px;
    align-content: start;
    min-height: 132px;
    color: inherit;
    text-decoration: none;
    border-radius: var(--radius-md);
  }
  .slide-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
  }
  /* 信号角标 + 帧序号：mono 只承载档案语义，琥珀单一信号色 */
  .slide-signal {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.08em;
    color: var(--color-primary);
  }
  .slide-index {
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--color-text-muted);
  }
  .slide-title {
    font-size: 30px;
    font-weight: 650;
    letter-spacing: -0.02em;
    line-height: 1.25;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .slide:hover .slide-title { color: var(--color-primary-strong); }
  .slide-meta { font-size: 12px; color: var(--color-text-muted); }

  .dots { display: flex; gap: 6px; margin-top: 14px; }
  .dot {
    width: 22px;
    height: 2px;
    padding: 0;
    border: 0;
    border-radius: 1px;
    background: var(--color-border-strong);
    cursor: pointer;
    transition: background var(--transition-fast);
  }
  .dot:hover { background: var(--color-text-muted); }
  .dot-active { background: var(--color-primary); }

  /* ── 新授权信号条：sunken 碳面带 + 琥珀钥匙，和上下分节流拉开层级 ── */
  .grants {
    margin-top: 28px;
    padding: 14px 16px;
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-lg);
  }
  .grants-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin-bottom: 6px;
  }
  .grants-tag {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.08em;
    color: var(--color-primary);
  }
  .grants-note { font-size: 12px; color: var(--color-text-muted); }
  .grants-list { display: grid; }
  .grant-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    margin: 0 -8px;
    border-bottom: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    color: inherit;
    text-decoration: none;
    transition: background var(--transition-fast);
  }
  .grant-row:last-child { border-bottom: 0; }
  .grant-row:hover { background: var(--color-hover); }
  .grant-ic { flex: none; display: inline-flex; color: var(--color-primary); }
  .grant-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 500;
  }
  .grant-context {
    flex: none;
    max-width: 45%;
    margin-left: auto;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--color-text-secondary);
  }
  .grant-time { flex: none; font-size: 12px; color: var(--color-text-muted); }

  /* ── 功能条：单行紧凑轮播讲功能（授权/提及/任务关联/附件/批注）。
     纯 CSS 模拟界面——不用 GIF 素材，矢量、随主题变色；{#key} 重建保证
     只有当前帧在 DOM 里，动画从切换瞬间起跑，与轮播同周期 var(--fms)。 */
  .features {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 14px;
    margin-top: 20px;
    padding: 8px 12px;
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-lg);
  }
  .features-tag {
    flex: none;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.08em;
    color: var(--color-primary);
  }
  .fstage {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    flex: 1 1 auto;
  }
  .ftext {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    animation: fTextIn 0.35s ease both;
  }
  @keyframes fTextIn {
    from { opacity: 0; transform: translateY(3px); }
  }
  .fcard-title { flex: none; font-size: 13px; font-weight: 600; }
  .fcard-line {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .fdots { display: flex; align-items: center; gap: 4px; margin-left: auto; }
  .fdot {
    position: relative;
    width: 14px;
    height: 3px;
    padding: 0;
    cursor: pointer;
    background: var(--color-border-strong);
    border: 0;
    border-radius: 2px;
    opacity: 0.4;
    overflow: hidden;
    transition: width var(--transition-fast), opacity var(--transition-fast);
  }
  .fdot:hover { opacity: 0.7; }
  .fdot-active { width: 24px; opacity: 1; }
  .fdot-active::after {
    content: '';
    position: absolute;
    inset: 0;
    background: var(--color-primary);
    transform-origin: left;
    animation: fProgress var(--fms) linear both;
  }
  @keyframes fProgress {
    from { transform: scaleX(0); }
    to { transform: scaleX(1); }
  }

  /* 演示区：132×44 小舞台，一帧一个完整构图 */
  .fdemo {
    position: relative;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 5px;
    width: 132px;
    height: 44px;
    padding: 8px;
    overflow: hidden;
    background: var(--color-bg);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
  }
  .fm-bar {
    display: block;
    height: 4px;
    border-radius: 2px;
    background: var(--color-border-strong);
    opacity: 0.5;
  }
  .w15 { width: 15%; }
  .w20 { width: 20%; }
  .w25 { width: 25%; }
  .w35 { width: 35%; }
  .w45 { width: 45%; }
  .w55 { width: 55%; }
  .w65 { width: 65%; }
  .fm-line { display: flex; align-items: center; gap: 4px; }
  .fm-line .fm-bar { flex: none; }

  /* 授权与权限：授权面板 + 「可阅读 → 可读写」徽章翻面 */
  .fm-pop {
    position: absolute;
    right: 5px;
    bottom: 5px;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 3px 5px;
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
  }
  .fm-ava { width: 8px; height: 8px; border-radius: 50%; background: var(--color-text-muted); }
  .fm-badge {
    position: relative;
    padding: 2px 4px;
    font-size: 8px;
    font-style: normal;
    line-height: 1;
    color: var(--color-text-muted);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sm);
  }
  .fm-badge .w {
    position: absolute;
    left: 4px;
    top: 50%;
    transform: translateY(-50%);
    white-space: nowrap;
    opacity: 0;
    color: var(--color-primary);
  }

  /* @提及：芯片打进正文 + 通知点 */
  .fm-chip {
    flex: none;
    padding: 2px 4px;
    font-size: 8px;
    font-style: normal;
    line-height: 1;
    color: var(--color-primary);
    background: var(--color-primary-soft);
    border-radius: var(--radius-sm);
    transform-origin: left;
  }
  .fm-caret { flex: none; width: 1px; height: 8px; background: var(--color-text-muted); }
  .fm-ping {
    position: absolute;
    top: 5px;
    right: 5px;
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--color-primary);
  }

  /* 任务关联：任务钥匙停靠在文档名下 */
  .fm-task {
    position: absolute;
    left: 6px;
    bottom: 6px;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 2px 5px;
    font-family: var(--font-mono);
    font-size: 8px;
    color: var(--color-text-secondary);
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
  }
  .fm-dot { width: 4px; height: 4px; border-radius: 50%; background: var(--color-primary); }

  /* 附件预览：文件签投放区 */
  .fm-drop {
    position: absolute;
    inset: 5px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    border: 1px dashed var(--color-border-strong);
    border-radius: var(--radius-md);
  }
  .fm-file {
    padding: 2px 4px;
    font-family: var(--font-mono);
    font-size: 7px;
    font-style: normal;
    color: var(--color-text-muted);
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
  }

  /* 批注：刷亮一段文字 + 打字中的气泡 */
  .fm-hl {
    display: block;
    width: 30%;
    height: 4px;
    border-radius: 2px;
    background: var(--color-primary);
    opacity: 0.45;
    transform-origin: left;
  }
  .fm-note {
    position: absolute;
    right: 5px;
    top: 50%;
    transform: translateY(-50%);
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px 5px;
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md) var(--radius-md) var(--radius-md) 2px;
  }
  .fm-note i { width: 3px; height: 3px; border-radius: 50%; background: var(--color-text-muted); }

  /* 动画只存在当前帧（{#key} 重建起跑）；周期 = 轮播间隔 var(--fms)（JS FEATURE_MS 同源注入） */
  .fd-grant .fm-pop { animation: fRise var(--fms) ease-in-out infinite; }
  @keyframes fRise {
    0% { opacity: 0; transform: translateY(5px); }
    10%, 88% { opacity: 1; transform: none; }
    96%, 100% { opacity: 0; transform: translateY(5px); }
  }
  .fd-grant .fm-badge { animation: fBadge var(--fms) infinite; }
  @keyframes fBadge {
    0%, 40% { border-color: var(--color-border-strong); }
    52%, 86% { border-color: var(--color-primary); }
    94%, 100% { border-color: var(--color-border-strong); }
  }
  .fd-grant .fm-badge .r { animation: fSwapR var(--fms) infinite; }
  @keyframes fSwapR { 0%, 40% { opacity: 1; } 52%, 86% { opacity: 0; } 94%, 100% { opacity: 1; } }
  .fd-grant .fm-badge .w { animation: fSwapW var(--fms) infinite; }
  @keyframes fSwapW { 0%, 40% { opacity: 0; } 52%, 86% { opacity: 1; } 94%, 100% { opacity: 0; } }

  .fd-mention .fm-chip { animation: fChip var(--fms) infinite; }
  @keyframes fChip {
    0% { opacity: 0; transform: scaleX(0.4); }
    14%, 88% { opacity: 1; transform: none; }
    96%, 100% { opacity: 0; transform: scaleX(0.4); }
  }
  .fd-mention .fm-caret { animation: fCaret 1.1s steps(1) infinite; }
  @keyframes fCaret { 0%, 50% { opacity: 1; } 50.1%, 100% { opacity: 0; } }
  .fd-mention .fm-ping { animation: fPing var(--fms) infinite; }
  @keyframes fPing {
    0%, 30% { opacity: 0; transform: scale(0.5); }
    42% { opacity: 1; transform: scale(1); }
    56% { transform: scale(1.5); }
    70%, 88% { opacity: 1; transform: scale(1); }
    96%, 100% { opacity: 0; transform: scale(0.5); }
  }

  .fd-link .fm-task { animation: fDock var(--fms) ease-in-out infinite; }
  @keyframes fDock {
    0% { opacity: 0; transform: translateY(-8px); }
    16%, 86% { opacity: 1; transform: none; }
    94%, 100% { opacity: 0; transform: translateY(-8px); }
  }
  .fd-link .fm-dot { animation: fDot var(--fms) infinite; }
  @keyframes fDot {
    0%, 22% { transform: scale(1); }
    32% { transform: scale(1.8); }
    46%, 100% { transform: scale(1); }
  }

  .fd-attach .fm-file { animation: fFile var(--fms) ease-in-out infinite; }
  .fd-attach .fm-file:nth-child(2) { animation-delay: calc(var(--fms) / -4); }
  .fd-attach .fm-file:nth-child(3) { animation-delay: calc(var(--fms) / -2); }
  .fd-attach .fm-file:nth-child(4) { animation-delay: calc(var(--fms) * -0.75); }
  @keyframes fFile {
    0% { opacity: 0; transform: translateY(-7px); }
    7%, 72% { opacity: 1; transform: none; }
    80%, 100% { opacity: 0; transform: translateY(4px); }
  }

  .fd-note .fm-hl { animation: fHl var(--fms) ease-out infinite; }
  @keyframes fHl {
    0% { transform: scaleX(0); }
    20%, 100% { transform: scaleX(1); }
  }
  .fd-note .fm-note { animation: fNote var(--fms) infinite; }
  @keyframes fNote {
    0%, 26% { opacity: 0; transform: translateY(-50%) scale(0.7); }
    36%, 90% { opacity: 1; transform: translateY(-50%) scale(1); }
    98%, 100% { opacity: 0; transform: translateY(-50%) scale(0.7); }
  }
  .fd-note .fm-note i { animation: fTyping 1.2s infinite; }
  .fd-note .fm-note i:nth-child(2) { animation-delay: 0.2s; }
  .fd-note .fm-note i:nth-child(3) { animation-delay: 0.4s; }
  @keyframes fTyping { 0%, 100% { opacity: 0.3; } 50% { opacity: 1; } }

  /* reduced-motion：轮播 JS 已停，这里再把舞台上的循环动画一并按住 */
  @media (prefers-reduced-motion: reduce) {
    .fdot::after,
    .fdemo * { animation: none !important; }
  }

  /* ── 分节流：mono 琥珀档案编号 + 节名 + 注脚，发丝线压底 ── */
  .stream { margin-top: 30px; }
  .sec-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .sec-no {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.08em;
    color: var(--color-primary);
  }
  .sec-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
  .sec-title :global(svg) { color: var(--color-text-muted); }
  .sec-note { margin-left: auto; font-size: 12px; color: var(--color-text-muted); }

  /* 行式列表（Notion 语言：细分隔线 + hover 整行浅灰，无边框卡片）。
     与旧版 .doc-row 同源，但行是**全宽**的：上下文挤在中间、时间钉在右缘。 */
  .doc-list { display: grid; }
  .doc-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 8px;
    margin: 0 -8px;
    border-bottom: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    color: inherit;
    text-decoration: none;
    transition: background var(--transition-fast);
  }
  .doc-row:hover { background: var(--color-hover); }
  .doc-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 500;
  }
  .doc-context {
    flex: none;
    max-width: 45%;
    margin-left: auto;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .doc-time { flex: none; font-size: 12px; color: var(--color-text-muted); }

  /* ── 加载骨架：平色块呼吸（不用渐变，守 DESIGN.md）── */
  .hero-skeleton {
    margin-top: 20px;
    padding: 28px 0;
    border-top: 1px solid var(--color-border-weak);
    border-bottom: 1px solid var(--color-border-weak);
    display: grid;
    gap: 12px;
  }
  .skl {
    border-radius: var(--radius-md);
    background: var(--color-surface-raised);
    animation: skl-breathe 1.4s ease-in-out infinite;
  }
  .skl-signal { width: 140px; height: 11px; }
  .skl-title { width: 72%; height: 30px; }
  .skl-meta { width: 220px; height: 12px; }
  @keyframes skl-breathe {
    0%, 100% { opacity: 0.45; }
    50% { opacity: 1; }
  }
  @media (prefers-reduced-motion: reduce) {
    .skl { animation: none; }
  }

  .page-hint { margin: 24px 0 0; color: var(--color-text-muted); font-size: 13px; }

  @media (max-width: 720px) {
    .slide-title { font-size: 24px; }
    .masthead-hint { display: none; }
  }
</style>
