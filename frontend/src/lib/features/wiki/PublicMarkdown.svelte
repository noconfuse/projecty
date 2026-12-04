<script lang="ts">
  import { Marked } from 'marked';
  import hljs from 'highlight.js/lib/common';
  import DOMPurify from 'dompurify';
  import { browser } from '$app/environment';
  import { attachmentLinkOf, kindLabel, type PreviewKind } from './attachment-preview';
  import { renderMermaid } from './mermaid';
  import { copyText } from '$lib/utils/clipboard';
  // markdown → HTML 的唯一内核：与助手端 WikiMarkdown 共用同一份规则。
  // 两端只注入平台差异（外链 target、mermaid、附件判定），渲染逻辑不再各抄一份。
  import {
    makeHighlighter, makeRenderers, SANITIZE_CONFIG, ICONS
  } from '$lib/wiki-render/core';

  const { copy: COPY_ICON, check: CHECK_ICON, alert: ALERT_ICON } = ICONS;

  /**
   * **公开页**的 markdown 正文渲染（不登录也能看的那两处：`/manual/<slug>` 与 `/p/<id>`）。
   *
   * 收口前这套正文样式与 `:global()` 规则在 `PublicManualView` 里，普通文档的公开页要用
   * 同一套 —— 再抄一份就是第三份副本（站内已有 `AttachmentPreview` /
   * `WikiAttachmentPreview` / `AgentGuideModal` 三处同款写法），改一处漏两处的老问题。
   *
   * 渲染走 `marked`（隔离实例，避免污染站内其他 marked 消费者）+ `DOMPurify`；
   * 代码块经 `highlight.js` 高亮，面板 + 语言标签 + 复制按钮，跟随站点深浅主题，
   * 与 WikiEditor 的 CodeMirror 代码块同一套 --code-hl-* 色板（GitHub-dark / GitHub-light）。
   * **不复用 `WikiEditor`**：那个要挂 Yjs 协作连接（要登录、要 WS），公开页用不上也不该要。
   *
   * ⚠️ 正文里图片的 src 是**站内绝对路径**（图床 `/api/v1/wiki/images/<id>/content`、
   *    手册插图 `/api/v1/wiki/manual-assets/<name>`），而那两个接口本来就不要求登录
   *    ⇒ 公开页能正常显示。改那两条路由要同步看这里。
   * ⚠️ 正文里的**附件链接**同理：`/api/v1/wiki/files/<id>/content` 也不要求登录
   *    ⇒ 把文档公开，等于把正文里引用的附件也一起公开了。这是既有的接口形状，
   *    不是这里引入的；界面上要在「公网公开」那一档旁边说清楚。
   *    渲染形态与编辑器对齐：音/视频内嵌播放、图片附件直接显示、其余附件为类型卡片
   *    （见 renderer.link 的 attachmentLinkOf 增强，判定逻辑与编辑器同源）。
   *
   * ⚠️ `compact` 是给**卡片缩略图**用的（2026-10-09 起：文档模板选择弹窗的模板卡片）。
   *    模板弹窗要「看到真实渲染后的样子」，但卡片只有 ~250px 宽 —— 按公开页的字号渲染
   *    会变成一屏一两个字。所以这里给同一套 DOM 加一档密度，**而不是再抄一份渲染**
   *    （站内同款 markdown 渲染已经有 4 份副本了，别再加第 5 份）。
   *    默认 `false` ⇒ `/manual/<slug>` 与 `/p/<id>` 的行为**零变化**。
   */
  let {
    markdown,
    title = null,
    compact = false,
    mediaStyles = null,
  }: {
    markdown: string;
    title?: string | null;
    compact?: boolean;
    /** 媒体展示尺寸(后端从 crdt_state 提取):图片 src→缩放比例,音/视频 URL→px 宽度 */
    mediaStyles?: {
      image_ratios?: Record<string, number>;
      media_widths?: Record<string, number>;
    } | null;
  } = $props();

  // 渲染规则全在共享内核里；这里只注入网站端的平台差异：
  //   · mermaid —— 源码块打 data-mermaid，下方 $effect 懒加载渲染成 SVG；
  //   · 附件判定 —— 与编辑器 attachmentDecoration 同口径（视频/音频内嵌、图片直显、其余卡片）；
  //   · 外链 —— 公开页保持当前窗口打开（助手端 WebView 才需要 _blank）。
  // 隔离实例：不碰全局 marked，避免影响站内其他 marked 消费者。
  const md = new Marked();
  md.use({
    renderer: makeRenderers({
      highlight: makeHighlighter(hljs),
      mermaid: true,
      attachmentOf: attachmentLinkOf,
      kindLabel: (k) => kindLabel(k as PreviewKind),
      externalLinkTarget: false
    })
  });

  /**
   * ⚠️ `DOMPurify` 只在浏览器里有 DOM —— SSR（构建期预渲染）时**不能调**，否则整个预渲染直接炸。
   *    所以服务端这一趟跳过消毒。
   *
   *    这样安全吗：预渲染的消费者只有**内置手册**（`/manual/*`，内容是仓库里的可信 md，
   *    不是用户输入）；而真正吃用户内容的公开文档 `/p/<id>` 是**纯客户端渲染**
   *    （`(public)` 组没开 ssr）⇒ 永远走 `browser === true` 那一支，消毒照旧。
   *    以后若要把 `/p/<id>` 也预渲染，这里必须先换成 isomorphic-dompurify。
   */
  // 正文只认 Markdown 原生语义：HTML 标签保持实体化按字面显示，不做复原。
  // 与助手端共用同一份内核，两端表现一致；要强调靠标题层级 / **加粗**，不是 style。
  const rawHtml = $derived(String(md.parse(markdown ?? '')));
  // DOMPurify 白名单（SANITIZE_CONFIG 由内核统一给出）：input 供 GFM 待办，
  // loading/媒体属性供图片与内嵌播放器。危险属性照旧由 DOMPurify 剥离。
  const html = $derived(browser ? DOMPurify.sanitize(rawHtml, SANITIZE_CONFIG) : rawHtml);

  // 复制按钮：事件委托（{@html} 注入的按钮没法逐个绑定；不写 onclick 属性
  // 是为了避开 a11y「非交互元素挂鼠标监听」告警 —— 实际交互元素是内部的 button）。
  // 内网 http 环境 navigator.clipboard 不可用 ⇒ execCommand 兜底。
  let articleEl: HTMLElement | undefined = $state();

  /**
   * 还原编辑器里的媒体尺寸：图片按比例(ratio × 正文列宽)、音/视频按 px 定宽。
   * 依赖 `html` —— 正文一变 DOM 重建,尺寸要重新套一遍。
   * 匹配用 getAttribute('src') 的**原始值**(与 crdt 里存的 URL 逐字节一致),
   * 不用 .src 属性(那个会被浏览器补全成绝对 URL,对不上 key)。
   */
  $effect(() => {
    const el = articleEl;
    void html;
    if (!el || !mediaStyles) return;
    el.querySelectorAll('img').forEach((img) => {
      const ratio = mediaStyles.image_ratios?.[img.getAttribute('src') ?? ''];
      if (typeof ratio === 'number' && ratio > 0 && ratio !== 1) {
        img.style.maxWidth = `${ratio * 100}%`;
      }
    });
    el.querySelectorAll('video, audio').forEach((media) => {
      const w = mediaStyles.media_widths?.[media.getAttribute('src') ?? ''];
      if (typeof w === 'number' && w > 0) {
        // 定宽套在 figure 上(媒体保持 width:100% 跟随),caption 与媒体同宽;
        // 与编辑器 applyStoredWidth 同口径:定宽后不再吃 CSS 的 max-height 限高,
        // 否则竖长视频被限高之后加宽只会左右留黑边。
        const target = (media.closest('figure.pub-media') ?? media) as HTMLElement;
        target.style.width = `${Math.round(w)}px`;
        target.style.maxWidth = '100%';
        (media as HTMLElement).style.maxHeight = 'none';
      }
    });
  });
  $effect(() => {
    const el = articleEl;
    if (!el) return;
    el.addEventListener('click', handleCopyClick);
    return () => el.removeEventListener('click', handleCopyClick);
  });

  /**
   * Mermaid 图表渲染: 找带 data-mermaid 的源码块, 懒加载 mermaid 渲染成 SVG 后整块替换。
   * 失败保留源码块兜底 (语法错误的源码本身就是最清楚的现场)。
   * 依赖 `html` —— 正文一变 DOM 重建, 要重新渲染一遍; cancelled + isConnected 防旧渲染写进新 DOM。
   * SVG 不再过 DOMPurify (会剥掉 foreignObject 等合法标签), 安全性由 mermaid securityLevel:'strict' 兜底。
   */
  $effect(() => {
    const el = articleEl;
    void html;
    if (!el) return;
    const blocks = el.querySelectorAll<HTMLElement>('.code-block[data-mermaid]');
    if (blocks.length === 0) return;
    let cancelled = false;
    blocks.forEach((block) => {
      const source = block.querySelector('pre code')?.textContent ?? '';
      if (!source.trim()) return;
      renderMermaid(source)
        .then((result) => {
          if (cancelled || !block.isConnected || 'error' in result) return;
          const diagram = document.createElement('div');
          diagram.className = 'mermaid-diagram';
          diagram.innerHTML = result.svg;
          block.replaceWith(diagram);
        })
        .catch(() => {});
    });
    return () => {
      cancelled = true;
    };
  });

  function handleCopyClick(e: MouseEvent) {
    const btn = (e.target as HTMLElement | null)?.closest?.('.code-copy-btn');
    if (!(btn instanceof HTMLButtonElement)) return;
    const code = btn.closest('.code-block')?.querySelector('pre code');
    void copyCode(code?.textContent ?? '', btn);
  }

  async function copyCode(text: string, btn: HTMLButtonElement) {
    const ok = await copyText(text);
    btn.innerHTML = ok ? CHECK_ICON : ALERT_ICON;
    btn.title = ok ? '已复制代码' : '复制失败，请手动选择';
    btn.classList.toggle('copied', ok);
    window.setTimeout(() => {
      btn.innerHTML = COPY_ICON;
      btn.title = '复制代码';
      btn.classList.remove('copied');
    }, 1500);
  }
</script>

<article class="public-markdown" class:compact bind:this={articleEl}>
  {#if title}<h1 class="doc-title">{title}</h1>{/if}
  {@html html}
</article>

<style>
  .public-markdown {
    min-width: 0;
    font-size: 15px;
    line-height: 1.75;
  }
  .doc-title {
    margin: 0 0 24px;
    font-size: 30px;
    line-height: 1.25;
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  /* 正文由 marked 产出、经 DOMPurify 消毒后注入 ⇒ 这些元素不在本组件的模板里，
     必须走 :global()，否则 Svelte 会当未使用选择器剪掉。 */
  .public-markdown :global(h2) {
    margin: 40px 0 14px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--color-border-weak);
    font-size: 20px;
    font-weight: 600;
  }
  .public-markdown :global(h3) {
    margin: 28px 0 10px;
    font-size: 16px;
    font-weight: 600;
  }
  .public-markdown :global(p) { margin: 12px 0; }
  .public-markdown :global(ul),
  .public-markdown :global(ol) { margin: 12px 0; padding-left: 22px; }
  .public-markdown :global(li) { margin: 4px 0; }
  .public-markdown :global(a) { color: var(--color-primary); text-decoration: none; }
  .public-markdown :global(a:hover) { text-decoration: underline; }
  .public-markdown :global(strong) { font-weight: 600; }
  .public-markdown :global(code) {
    padding: 1px 5px;
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    font-family: var(--font-mono);
    font-size: 0.88em;
  }
  /* 代码块: 跟随站点主题 (深=GitHub-dark / 浅=GitHub-light 面板), 与 WikiEditor CodeMirror
     代码块同一套 --code-hl-* 变量与色板 —— 两处调色只改变量值。 */
  .public-markdown :global(.code-block) {
    --code-bg: #0f172a;
    --code-head-bg: #1e293b;
    --code-border: rgba(148, 163, 184, 0.22);
    --code-muted: #94a3b8;
    --code-text: #e2e8f0;
    --code-hl-comment: #8b98ab;
    --code-hl-keyword: #ff7b72;
    --code-hl-string: #a5d6ff;
    --code-hl-number: #79c0ff;
    --code-hl-fn: #d2a8ff;
    --code-hl-type: #ffa657;
    --code-hl-prop: #79c0ff;
    --code-hl-tag: #7ee787;
    --code-hl-op: #c9d1d9;
    --code-hl-meta: #8b98ab;
    --code-hl-deleted: #ffa198;
    --code-hl-inserted: #7ee787;
    margin: 14px 0;
    overflow: hidden;
    border: 1px solid var(--code-border);
    border-radius: var(--radius-md);
    background: var(--code-bg);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.04);
  }
  :global(:root[data-theme='light']) .public-markdown :global(.code-block) {
    --code-bg: #f6f8fa;
    --code-head-bg: #eaeef2;
    --code-border: rgba(31, 35, 40, 0.15);
    --code-muted: #57606a;
    --code-text: #1f2328;
    --code-hl-comment: #6e7781;
    --code-hl-keyword: #cf222e;
    --code-hl-string: #0a3069;
    --code-hl-number: #0550ae;
    --code-hl-fn: #8250df;
    --code-hl-type: #953800;
    --code-hl-prop: #0550ae;
    --code-hl-tag: #116329;
    --code-hl-op: #57606a;
    --code-hl-meta: #6e7781;
    --code-hl-deleted: #82071e;
    --code-hl-inserted: #116329;
    box-shadow: none;
  }
  /* Mermaid 图表 (渲染成功后整块替换源码块): 图居中 + 上限高, 与编辑器内预览同口径 */
  .public-markdown :global(.mermaid-diagram) {
    display: flex;
    justify-content: center;
    margin: 14px 0;
    padding: 12px 8px;
    overflow: auto;
    max-height: 640px;
  }
  .public-markdown :global(.code-block-head) {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 5px 10px 5px 14px;
    border-bottom: 1px solid var(--code-border);
    background: var(--code-head-bg);
  }
  .public-markdown :global(.code-block-lang) {
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    color: var(--code-muted);
  }
  .public-markdown :global(.code-copy-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--code-border);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--code-muted);
    cursor: pointer;
  }
  .public-markdown :global(.code-copy-btn:hover) {
    border-color: var(--code-muted);
    background: color-mix(in srgb, var(--code-muted) 14%, transparent);
    color: var(--code-text);
  }
  .public-markdown :global(.code-copy-btn.copied) {
    border-color: var(--code-hl-inserted);
    color: var(--code-hl-inserted);
  }
  .public-markdown :global(.code-block pre) {
    margin: 0;
    padding: 14px 16px;
    overflow-x: auto;
  }
  .public-markdown :global(pre code) {
    padding: 0;
    background: none;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.65;
    color: var(--code-text);
  }
  .public-markdown :global(pre code::selection) { background: rgba(56, 139, 253, 0.28); }

  /* hljs 语法色板 (与编辑器 HighlightStyle 同一套 --code-hl-* 变量, 深浅主题都跟着切) */
  .public-markdown :global(.hljs-comment),
  .public-markdown :global(.hljs-quote) { color: var(--code-hl-comment); font-style: italic; }
  .public-markdown :global(.hljs-keyword),
  .public-markdown :global(.hljs-selector-tag),
  .public-markdown :global(.hljs-doctag),
  .public-markdown :global(.hljs-template-tag) { color: var(--code-hl-keyword); }
  .public-markdown :global(.hljs-string),
  .public-markdown :global(.hljs-regexp) { color: var(--code-hl-string); }
  .public-markdown :global(.hljs-number),
  .public-markdown :global(.hljs-literal),
  .public-markdown :global(.hljs-symbol) { color: var(--code-hl-number); }
  .public-markdown :global(.hljs-title),
  .public-markdown :global(.hljs-section) { color: var(--code-hl-fn); }
  .public-markdown :global(.hljs-title.class_),
  .public-markdown :global(.hljs-type),
  .public-markdown :global(.hljs-built_in) { color: var(--code-hl-type); }
  .public-markdown :global(.hljs-attr),
  .public-markdown :global(.hljs-attribute),
  .public-markdown :global(.hljs-variable),
  .public-markdown :global(.hljs-template-variable) { color: var(--code-hl-prop); }
  .public-markdown :global(.hljs-name),
  .public-markdown :global(.hljs-selector-id),
  .public-markdown :global(.hljs-selector-class) { color: var(--code-hl-tag); }
  .public-markdown :global(.hljs-tag),
  .public-markdown :global(.hljs-punctuation),
  .public-markdown :global(.hljs-operator) { color: var(--code-hl-op); }
  .public-markdown :global(.hljs-meta) { color: var(--code-hl-meta); }
  .public-markdown :global(.hljs-deletion) { color: var(--code-hl-deleted); }
  .public-markdown :global(.hljs-addition) { color: var(--code-hl-inserted); }
  .public-markdown :global(.hljs-emphasis) { font-style: italic; }
  .public-markdown :global(.hljs-strong) { font-weight: 600; }
  .public-markdown :global(blockquote) {
    margin: 14px 0;
    padding: 10px 14px;
    border-left: 3px solid var(--color-primary);
    border-radius: 0 var(--radius-md) var(--radius-md) 0;
    background: var(--color-primary-soft);
    color: var(--color-text-secondary);
  }
  .public-markdown :global(blockquote p) { margin: 0; }
  .public-markdown :global(img) {
    display: block;
    max-width: 100%;
    height: auto;
    /* 水平 auto: 与编辑器 image-block 同口径居中 (缩窄/自然宽小于列宽时不再靠左) */
    margin: 16px auto;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
  }
  /* 图注：正文里写成 `*说明*`，渲染出来是「整段只有一个 <em>」的 <p>。 */
  .public-markdown :global(p > em:only-child) {
    display: block;
    margin: -8px 0 20px;
    font-size: 12.5px;
    font-style: normal;
    text-align: center;
    color: var(--color-text-muted);
  }
  .public-markdown :global(table) {
    width: 100%;
    margin: 16px 0;
    border-collapse: collapse;
    font-size: 13.5px;
  }
  .public-markdown :global(th),
  .public-markdown :global(td) {
    padding: 8px 12px;
    border: 1px solid var(--color-border);
    text-align: left;
    vertical-align: top;
  }
  .public-markdown :global(th) { background: var(--color-surface-raised); font-weight: 600; }
  .public-markdown :global(hr) {
    margin: 32px 0;
    border: 0;
    border-top: 1px solid var(--color-border);
  }

  /* 待办列表（GFM task list）：marked 输出 disabled checkbox，对齐编辑器的勾选态展示。
     tight list 时 input 是 li 的直接子节点；loose list 时包在 li 的第一个 <p> 里。 */
  .public-markdown :global(li:has(> input[type="checkbox"]:first-child)),
  .public-markdown :global(li:has(> p:first-child > input[type="checkbox"]:first-child)) {
    list-style: none;
    margin-left: -20px;
  }
  .public-markdown :global(li input[type="checkbox"]) {
    width: 14px;
    height: 14px;
    margin: 0 6px 0 0;
    vertical-align: -2px;
    accent-color: var(--color-primary);
  }

  /* 内嵌媒体（视频/音频附件）：与编辑器里「播放器 + 文件名 caption」同形态。
     figure 水平 auto + 默认上限宽 ⇒ 居中 (编辑器口径: 视频 760px / 音频 520px);
     用户在编辑器拖过宽度时, mediaStyles 内联 width/max-width 覆盖此处默认值。 */
  .public-markdown :global(.pub-media) {
    margin: 16px auto;
    max-width: min(760px, 100%);
  }
  .public-markdown :global(.pub-media-audio) {
    max-width: min(520px, 100%);
  }
  .public-markdown :global(.pub-media video) {
    display: block;
    width: 100%;
    max-height: 480px;
    /* contain 兜底: 竖长视频被 max-height 限高后画面 letterbox 不拉伸 (同编辑器 video 那套) */
    object-fit: contain;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    background: #000;
  }
  .public-markdown :global(.pub-media audio) { display: block; width: 100%; height: 36px; }
  .public-markdown :global(.pub-media figcaption) {
    margin-top: 6px;
    font-size: 12.5px;
    text-align: center;
    color: var(--color-text-muted);
  }

  /* 附件卡片（pdf/docx/xlsx/…）：类型 chip + 文件名，点击新窗口打开/下载 */
  .public-markdown :global(.pub-att) {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    max-width: 100%;
    margin: 2px 0;
    padding: 6px 12px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    background: var(--color-surface-sunken);
    color: var(--color-text);
    font-size: 13px;
    vertical-align: middle;
  }
  .public-markdown :global(.pub-att:hover) { border-color: var(--color-primary); text-decoration: none; }
  .public-markdown :global(.pub-att-kind) {
    flex: none;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--color-primary-soft);
    color: var(--color-primary-strong);
    font-size: 11px;
    font-weight: 600;
  }
  .public-markdown :global(.pub-att-name) {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 12.5px;
  }

  /* ── compact：卡片缩略图那一档 ───────────────────────────────────────────
     选择器写成 `.public-markdown.compact :global(x)`（0,2,1）比上面的
     `.public-markdown :global(x)`（0,1,1）高一档，所以不用 !important 也能盖住。
     ⚠️ 别把这一档的规则并进上面那批 —— 那会连带改掉公开页的字号。 */
  .public-markdown.compact {
    font-size: 12px;
    line-height: 1.6;
  }
  .public-markdown.compact :global(h1) { margin: 0 0 8px; font-size: 15px; line-height: 1.35; font-weight: 600; }
  .public-markdown.compact :global(h2) { margin: 12px 0 6px; padding-bottom: 4px; font-size: 13px; }
  .public-markdown.compact :global(h3) { margin: 10px 0 4px; font-size: 12px; }
  .public-markdown.compact :global(p) { margin: 6px 0; }
  .public-markdown.compact :global(ul),
  .public-markdown.compact :global(ol) { margin: 6px 0; padding-left: 16px; }
  .public-markdown.compact :global(li) { margin: 2px 0; }
  .public-markdown.compact :global(blockquote) { margin: 8px 0; padding: 6px 10px; }
  .public-markdown.compact :global(.code-block) { margin: 8px 0; }
  .public-markdown.compact :global(.code-block-head) { display: none; }
  .public-markdown.compact :global(.code-block pre) { padding: 8px 10px; }
  .public-markdown.compact :global(pre code) { font-size: 11px; }
  .public-markdown.compact :global(table) { margin: 8px 0; font-size: 11px; }
  .public-markdown.compact :global(th),
  .public-markdown.compact :global(td) { padding: 4px 6px; }
  .public-markdown.compact :global(img) { margin: 8px auto; }
  .public-markdown.compact :global(hr) { margin: 12px 0; }
  .public-markdown.compact :global(.pub-media) { margin: 8px auto; }
  .public-markdown.compact :global(.pub-att) { padding: 3px 8px; font-size: 11px; }

  @media (max-width: 900px) {
    .doc-title { font-size: 24px; }
  }
</style>
