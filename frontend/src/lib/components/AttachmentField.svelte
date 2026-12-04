<script lang="ts">
  // Notion 风格附件字段:已上传/上传中文件行 + 底部「添加文件」入口,描述区与评论共用。
  // 行渲染由调用方以 snippet 传入(复用页面的 attachmentRow/uploadRow),组件只负责容器与文件选择。
  import type { Snippet } from 'svelte';
  import type { Attachment } from '$lib/api/types';

  interface Props {
    label?: string;
    // 已上传附件(渲染为 attachmentRow)
    attachments: Attachment[];
    // 上传中/失败任务(渲染为 uploadRow)
    uploads: unknown[];
    busy?: boolean;
    // 用户选中文件后回调(组件不关心具体上传逻辑)
    onFiles: (files: File[]) => void;
    onRemove: (item: Attachment) => void;
    itemRow?: Snippet<[{ item: Attachment; onRemove: (item: Attachment) => void }]>;
    uploadItemRow?: Snippet<[{ item: unknown }]>;
    // 是否还有内容需要收起进高亮盒(空态时按钮更大更明显)
    placeholder?: string;
    // 隐藏底部「添加文件」按钮与内置 file input(按钮/上传由外部标题区提供),仅展示列表。
    hideAdd?: boolean;
  }

  let {
    label = '添加文件',
    attachments,
    uploads,
    busy = false,
    onFiles,
    onRemove,
    itemRow,
    uploadItemRow,
    placeholder = '点击添加文件…',
    // 隐藏底部按钮与内置文件选择(按钮由外部标题区提供),仅展示列表。
    hideAdd = false
  }: Props = $props();

  let fileInput = $state<HTMLInputElement | null>(null);

  function pickFiles(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    input.value = '';
    if (!files.length) return;
    onFiles(files);
  }

  const hasItems = $derived(attachments.length > 0 || uploads.length > 0);
</script>

<div class="af-field" class:empty={!hasItems}>
  {#if hasItems}
    <div class="af-list">
      {#each attachments as item (item.id)}
        {#if itemRow}
          {@render itemRow({ item, onRemove })}
        {/if}
      {/each}
      {#each uploads as item (String((item as { key?: string }).key))}
        {#if uploadItemRow}
          {@render uploadItemRow({ item })}
        {/if}
      {/each}
    </div>
  {/if}

  {#if !hideAdd}
    <input type="file" multiple hidden bind:this={fileInput} onchange={pickFiles} />
    <button type="button" class="af-add" class:empty={!hasItems} disabled={busy} onclick={() => fileInput?.click()}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
      <span>{hasItems ? label : placeholder}</span>
    </button>
  {/if}
</div>

<style>
  .af-field { display: grid; gap: 8px; min-width: 0; }
  .af-field.empty { justify-items: stretch; }

  .af-list { display: grid; gap: 6px; min-width: 0; }

  .af-add {
    display: inline-flex; align-items: center; justify-content: center; gap: 6px;
    min-height: 32px; padding: 6px 10px;
    border: 1px dashed var(--color-border); border-radius: var(--radius-md);
    background: transparent; color: var(--color-text-muted);
    font-size: 12.5px; line-height: 1; cursor: pointer;
    transition: color var(--transition-fast), border-color var(--transition-fast), background-color var(--transition-fast);
    width: 100%;
  }
  .af-add svg { width: 14px; height: 14px; flex: none; display: block; }
  .af-add span { display: inline-flex; align-items: center; line-height: 1; }
  .af-add:hover:not(:disabled) { color: var(--color-primary-strong); border-color: var(--color-primary); background: var(--color-surface); }
  .af-add:disabled { opacity: 0.55; cursor: not-allowed; }
</style>
