<script lang="ts">
  import { onMount } from 'svelte';
  import BrandMark from '$lib/components/BrandMark.svelte';
  import PublicMarkdown from './PublicMarkdown.svelte';
  import { fetchPublicDoc, type PublicDoc } from '$lib/api/wikis';

  /**
   * 单篇公开文档阅读页 —— **不要求登录**。
   *
   * 与 `PublicManualView`（手册整本公开）并列的第二类公开页：这里只公开**一篇**普通文档，
   * 前提是它的可见范围被设成了「公网公开」（`visibility === 'internet'`）。
   *
   * 与手册页一样**刻意不在 `(app)` 分组里**：不套 AppShell、不跳登录、不碰任何需要权限的
   * 数据。服务端只返回标题与正文 —— 没有 `scope` / `created_by` / `folder_id` 这类内部字段。
   *
   * ⚠️ 关掉「公网公开」之后这个地址**立刻** 404（服务端没有缓存，每次请求都现查）。
   * ⚠️ 正文里的图片与附件链接（`/api/v1/wiki/images|files/<id>/content`）本身不要求登录
   *    ⇒ 把文档公开，等于它们也一起公开。这是既有的接口形状，不是这一页引入的。
   */
  let { wikiId }: { wikiId: string } = $props();

  let doc = $state<PublicDoc | null>(null);
  let loading = $state(true);
  let error = $state('');

  onMount(async () => {
    try {
      doc = (await fetchPublicDoc(wikiId)).data;
    } catch (e) {
      error = e instanceof Error ? e.message : '文档读取失败';
    } finally {
      loading = false;
    }
  });
</script>

<svelte:head>
  <title>{doc ? `${doc.title} · 朴捷` : '朴捷'}</title>
</svelte:head>

<div class="public-page">
  <header class="public-topbar">
    <a class="brand" href="/">
      <BrandMark size={26} />
      <span class="brand-sub">公开文档</span>
    </a>
    <!-- CTA 一律是「登录」：产品没有自助注册入口（账号由管理员创建）。 -->
    <a class="btn btn-primary" href="/login">登录</a>
  </header>

  {#if loading}
    <main class="public-state"><p>正在加载…</p></main>
  {:else if doc}
    <div class="public-layout">
      <PublicMarkdown markdown={doc.content} title={doc.title} mediaStyles={doc.media_styles ?? null} />
    </div>
  {:else}
    <!-- 不存在 / 没开公网 / 已删除，服务端一律 404 且不区分 ⇒ 这里也只给一句笼统的话，
         不暗示「这个 id 是存在的」。 -->
    <main class="public-state">
      <p class="err">{error || '这篇文档没有公开，或者已经取消公开了。'}</p>
      <a class="btn btn-primary" href="/login">登录</a>
    </main>
  {/if}
</div>

<style>
  .public-page {
    min-height: 100vh;
    background: var(--color-bg);
    color: var(--color-text);
  }

  .public-topbar {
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

  .public-state {
    display: grid;
    justify-items: center;
    gap: 14px;
    padding: 96px 24px;
    text-align: center;
    color: var(--color-text-muted);
  }
  .public-state .err { margin: 0; color: var(--color-text-secondary); }

  .public-layout {
    width: min(100%, 820px);
    margin: 0 auto;
    padding: 32px 24px 96px;
  }

  @media (max-width: 900px) {
    .public-layout { padding: 20px 16px 64px; }
  }
</style>
