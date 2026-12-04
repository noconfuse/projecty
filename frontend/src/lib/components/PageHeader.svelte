<script lang="ts">
  import type { Snippet } from 'svelte';

  let { title, description, actions, meta, titleActions }: {
    title: string;
    description?: string;
    actions?: Snippet;
    /** 标题下方的元信息行(视图/范围切换、统计)。用 .meta-row 全局类,
        与项目页 <header class="page-head"> 里那一条是同一套。 */
    meta?: Snippet;
    /** 渲染在 **标题同一行** 的右侧(页面级 tab 等)。与 actions 的区别:
        actions 靠右、flex-end 对齐文字块底部(描述/meta 那一行);
        titleActions 钉在 h1 旁边,左侧文字块再高它也不往下走。 */
    titleActions?: Snippet;
  } = $props();
</script>

<header class="page-header">
  <div class="text">
    <div class="title-row">
      <h1>{title}</h1>
      {#if titleActions}<div class="title-actions">{@render titleActions()}</div>{/if}
    </div>
    {#if description}<p class="hint">{description}</p>{/if}
    {#if meta}<div class="meta-row">{@render meta()}</div>{/if}
  </div>
  {#if actions}
    <div class="actions">
      {@render actions()}
    </div>
  {/if}
</header>

<style>
  .page-header { display: flex; justify-content: space-between; align-items: flex-end; gap: 12px; margin-bottom: 16px; }
  /* flex: 1 让 .title-row 的 space-between 生效(titleActions 顶到行尾);
     meta-row 等内容本就左对齐,容器变宽不影响其位置 */
  .text { min-width: 0; flex: 1; }
  .title-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .title-actions { display: flex; align-items: center; gap: 8px; flex: none; }
  h1 { margin: 0; font-size: 20px; font-weight: 600; letter-spacing: -0.01em; }
  .hint { margin: 4px 0 0; color: var(--color-text-muted); font-size: 13px; }
  .text .meta-row { margin-top: 8px; }
  .actions { display: flex; align-items: center; gap: 8px; flex: none; }
  @media (max-width: 720px) {
    .page-header { flex-direction: column; align-items: stretch; }
  }
</style>
