<script lang="ts">
  import BrandMark from '$lib/components/BrandMark.svelte';
  import PublicMarkdown from './PublicMarkdown.svelte';
  import { MANUAL_PAGES, MANUAL_TITLE, findManualPage, summarize } from '$lib/manual/pages';

  /**
   * 公开手册阅读页 —— **不要求登录**，而且**整页在构建期预渲染**成静态 HTML
   * （正文、目录、标题、description 全在 HTML 里，爬虫不用跑 JS 就能读到）。
   *
   * ⚠️ 正文来自 `$lib/manual/pages`（构建期从仓库 `docs/manual/*.md` 读入），
   *    **不再走 `/wiki/public/manual` 接口** —— 那个接口只在运行时可用，而预渲染时
   *    后端并不在。两边读的是同一批文件（后端播种用的也是它们），所以内容一致。
   *
   * ⚠️ 正文里的图片是 `/api/v1/wiki/manual-assets/<name>` 的**绝对路径**（构建期由
   *    `asset:` 占位符重写而来，见 `$lib/manual/pages.ts`），而那个接口本来就是公开的
   *    ⇒ 不登录也能显示。改那条路由要同步看这里。
   */
  let { slug = null }: { slug?: string | null } = $props();

  const pages = MANUAL_PAGES;

  // 地址里的 slug 对不上（或没带）就落到第一页 —— 别给访客一个空白页。
  const current = $derived(findManualPage(slug));

  const description = $derived(summarize(current.markdown));

  /** 对外站点的绝对地址（构建期注入）。没配就不输出 canonical / og:url —— 别写一个假域名。 */
  const SITE = (import.meta.env.VITE_SITE_URL ?? '').replace(/\/$/, '');
  const canonical = $derived(SITE ? `${SITE}/manual/${current.slug}` : null);

  /**
   * 换页后的落点:地址带 `#关键词` 就滚到**文本包含该关键词**的章节标题(应用内
   * 「接入指南」弹窗的「详细 →」链接靠这个跳到对应章节),否则回顶部。
   *
   * 用文本匹配而非 heading id:中文标题生成 slug 又丑又脆(标题一改锚点就断),
   * 包含匹配只要关键词还留在标题里就有效。
   */
  function scrollToHash(): boolean {
    const raw = decodeURIComponent(window.location.hash.slice(1)).trim();
    if (!raw) return false;
    for (const h of document.querySelectorAll('.public-markdown h2, .public-markdown h3')) {
      if (h.textContent?.includes(raw)) {
        (h as HTMLElement).scrollIntoView({ block: 'start' });
        return true;
      }
    }
    return false;
  }

  // 翻页后停在上一页的滚动位置会让人以为「点了没反应」——换页就回到顶部(或锚点)。
  $effect(() => {
    void current.slug;
    if (!scrollToHash()) window.scrollTo({ top: 0 });
  });
</script>

<svelte:head>
  <title>{`${current.title} · ${MANUAL_TITLE}`}</title>
  <meta name="description" content={description} />
  <meta property="og:type" content="article" />
  <meta property="og:title" content={`${current.title} · ${MANUAL_TITLE}`} />
  <meta property="og:description" content={description} />
  {#if canonical}
    <link rel="canonical" href={canonical} />
    <meta property="og:url" content={canonical} />
  {/if}
</svelte:head>

<div class="manual-page">
  <header class="manual-topbar">
    <a class="brand" href="/manual">
      <BrandMark size={26} />
      <span class="brand-sub">使用手册</span>
    </a>
    <!-- CTA 一律是「登录」：产品没有自助注册入口（账号由管理员创建）。 -->
    <a class="btn btn-primary" href="/login">登录</a>
  </header>

  <div class="manual-layout">
    <nav class="manual-toc" aria-label="手册目录">
      <ol>
        {#each pages as page (page.slug)}
          <li>
            <a class:active={page.slug === current.slug} href={`/manual/${page.slug}`}>{page.title}</a>
          </li>
        {/each}
      </ol>
    </nav>
    <PublicMarkdown markdown={current.markdown} title={current.title} />
  </div>
</div>

<style>
  .manual-page {
    min-height: 100vh;
    background: var(--color-bg);
    color: var(--color-text);
  }

  .manual-topbar {
    position: sticky;
    top: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 12px 24px;
    background: var(--color-surface);
    border-bottom: 1px solid var(--color-border);
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    color: inherit;
    text-decoration: none;
  }
  .brand-sub {
    padding-left: 10px;
    border-left: 1px solid var(--color-border);
    font-size: 13px;
    font-weight: 500;
    color: var(--color-text-muted);
  }

  .manual-layout {
    display: grid;
    grid-template-columns: 232px minmax(0, 1fr);
    gap: 48px;
    width: min(100%, 1120px);
    margin: 0 auto;
    padding: 32px 24px 96px;
    align-items: start;
  }

  .manual-toc {
    position: sticky;
    top: 76px;
  }
  .manual-toc ol {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .manual-toc a {
    display: block;
    padding: 6px 10px;
    border-radius: var(--radius-md);
    font-size: 13px;
    line-height: 1.5;
    color: var(--color-text-muted);
    text-decoration: none;
  }
  .manual-toc a:hover {
    background: var(--color-hover);
    color: var(--color-text);
  }
  .manual-toc a.active {
    background: var(--color-primary-soft);
    color: var(--color-primary);
    font-weight: 600;
  }

  /* 正文（含 .doc-title 与所有 :global() 规则）搬去了 `PublicMarkdown.svelte` ——
     普通文档的公开页要用同一套，写在两处迟早漂移。 */

  /* hash 锚点滚动时别被 sticky 顶栏(约 61px)盖住章节标题。 */
  .manual-layout :global(.public-markdown h2),
  .manual-layout :global(.public-markdown h3) {
    scroll-margin-top: 72px;
  }

  @media (max-width: 900px) {
    .manual-layout {
      grid-template-columns: 1fr;
      gap: 20px;
      padding: 20px 16px 64px;
    }
    .manual-toc { position: static; }
    .manual-toc ol {
      display: flex;
      gap: 6px;
      overflow-x: auto;
      padding-bottom: 4px;
    }
    .manual-toc a {
      white-space: nowrap;
      border: 1px solid var(--color-border);
    }
  }
</style>
