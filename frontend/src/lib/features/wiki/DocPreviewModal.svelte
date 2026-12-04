<script lang="ts">
  import { ApiClientError } from '$lib/api/client';
  import { getWiki } from '$lib/api/wikis';
  import { toast } from '$lib/features/ui/toast.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import PublicMarkdown from './PublicMarkdown.svelte';

  // 文档只读预览弹层（2026-10-20 收口）：应用内「点文档标题」的默认落地 ——
  // 多数时候用户只想看一眼，直接跳进协同编辑器又重又容易误触；要编辑再从底栏
  // 「在知识库打开」（新标签）进完整页。渲染复用公开页 PublicMarkdown：
  // 一次 REST 拿 markdown 原文，不挂 Yjs 协同连接。
  // 已接入：任务详情（关联文档 / 正文提到 / 交接单）、项目文档列表。
  // 用法：父组件持有 doc（{id,title} | null），点击处赋值即开，onClose 里清空。
  let {
    doc,
    projectKey = '',
    onClose,
  }: {
    doc: { id: string; title: string } | null;
    projectKey?: string;
    onClose: () => void;
  } = $props();

  let markdown = $state<string | null>(null);
  // liveTitle：父组件给的标题可能是列表里的旧值，拉到详情后升级成权威标题。
  let liveTitle = $state('');

  $effect(() => {
    const current = doc;
    if (!current) return;
    markdown = null;
    liveTitle = current.title;
    let stale = false;
    getWiki(current.id)
      .then((res) => {
        if (stale) return; // 竞态守卫：等响应期间已换篇或已关闭
        liveTitle = res.data.title;
        markdown = res.data.markdown;
      })
      .catch((error: unknown) => {
        if (stale) return;
        toast.error(error instanceof ApiClientError ? error.message : '文档加载失败');
        onClose();
      });
    return () => {
      stale = true;
    };
  });
</script>

<Modal open={doc !== null} title={liveTitle || (doc?.title ?? '')} width={860} {onClose}>
  {#if markdown === null}
    <p class="doc-preview-loading">正在加载文档…</p>
  {:else}
    <PublicMarkdown {markdown} />
  {/if}
  {#snippet footer()}
    <a
      class="btn btn-secondary"
      href={`/wiki/${doc?.id ?? ''}${projectKey ? `?project=${encodeURIComponent(projectKey)}` : ''}`}
      target="_blank"
      rel="noopener noreferrer"
    ><Icon name="external" size={14} />在知识库打开</a>
    <button class="btn btn-primary" type="button" onclick={onClose}>关闭</button>
  {/snippet}
</Modal>

<style>
  .doc-preview-loading { margin: 0; color: var(--color-text-muted); font-size: 13px; }
</style>
