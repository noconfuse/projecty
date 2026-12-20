<script lang="ts">
  // 通用模态:遮罩 + surface-raised 卡片,Esc/点遮罩关闭,内容与底部按钮由调用方以 snippet 传入。
  // width 控制卡片宽度(px),默认 420;表单类模态可传更宽的值。
  // 标题栏右上角与 ModalSheet 同款关闭 icon —— 两套外壳不该一个有一个没有（2026-11-17 用户）。
  import Icon from '$lib/components/icons/Icon.svelte';
  let {
    open = false,
    title = '',
    width = 420,
    onClose,
    children,
    footer,
  }: {
    open?: boolean;
    title?: string;
    width?: number;
    onClose?: () => void;
    children?: import('svelte').Snippet;
    footer?: import('svelte').Snippet;
  } = $props();
</script>

<svelte:window onkeydown={(event) => { if (open && event.key === 'Escape') onClose?.(); }} />

{#if open}
  <!-- ⚠️ 两个 onkeydown 都**刻意放行 Escape**,并加了 `target === currentTarget` 收窄。
       原来卡片上是无差别的 `event.stopPropagation()` —— 它会把 Escape 一起拦掉,而关闭靠下面那个
       <svelte:window>,于是「焦点在弹窗内部时按 Esc 关不掉」(两个 wiki 页的「新建文档」弹窗带
       autofocus,焦点一进去就中招)。2026-10-01 修。
       收窄后:焦点在输入框里按 Enter 不会冒泡到遮罩(不会误关);只有焦点落在卡片自身时按 Enter
       才由卡片拦下。Escape 一律放行给 <svelte:window>,关闭只有那一个出口。 -->
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={() => onClose?.()}
    onkeydown={(event) => {
      if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
        event.preventDefault();
        onClose?.();
      }
    }}
  >
    <div
      class="modal-card"
      style="--modal-width: {width}px"
      role="dialog"
      aria-modal="true"
      aria-label={title}
      tabindex="-1"
      onclick={(event) => event.stopPropagation()}
      onkeydown={(event) => {
        if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
          event.stopPropagation();
        }
      }}
    >
      {#if title || onClose}
        <header class="modal-head">
          {#if title}<h2>{title}</h2>{/if}
          {#if onClose}
            <button class="close-btn" type="button" onclick={() => onClose()} aria-label="关闭">
              <Icon name="close" size={16} />
            </button>
          {/if}
        </header>
      {/if}
      <div class="modal-body">{@render children?.()}</div>
      {#if footer}<div class="form-actions modal-footer">{@render footer()}</div>{/if}
    </div>
  </div>
{/if}

<style>
  .modal-backdrop { position: fixed; inset: 0; z-index: 1000; display: grid; place-items: center; padding: 24px; background: var(--color-scrim); }
  /* 卡片是 flex 列:标题与底栏固定,内容区(modal-body)单独滚动 —— 长表单不会再把底栏按钮挤出卡片。
     与 ModalSheet 的 head/body/foot 结构对齐,2026-10-16 统一。 */
  .modal-card { width: min(100%, var(--modal-width, 420px)); max-height: 80vh; display: flex; flex-direction: column; overflow: hidden; background: var(--color-surface-raised); border: 1px solid var(--color-border); border-radius: var(--radius-lg); box-shadow: var(--shadow-modal); padding: 20px; }
  .modal-head { flex: none; display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 12px; }
  .modal-head h2 { margin: 0; font-size: 15px; font-weight: 500; color: var(--color-text); }
  .close-btn {
    flex: none;
    display: inline-grid; place-items: center;
    width: 28px; height: 28px; padding: 0;
    border: 0; background: transparent; color: var(--color-text-muted);
    border-radius: var(--radius-sm); cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  .close-btn:hover { background: var(--color-hover); color: var(--color-text); }
  .modal-body { flex: 1; min-height: 0; overflow-y: auto; color: var(--color-text-secondary); font-size: 13px; line-height: 1.6; }
  /* 横向布局(右对齐 / gap 8px)来自全局 .form-actions。
     2026-10-20 去掉底栏上边框（连带拆掉为它服务的负 margin 贯通技巧）——
     确认/原因类小弹窗里那条分隔线把「内容区」和「按钮区」切得太生硬，纯属噪音。 */
  .modal-footer { flex: none; margin-top: 16px; }
</style>
