<script lang="ts">
  // 带「标题栏 + 底栏」的模态外壳。CreateProjectModal / CreateDepartmentModal 共用它。
  // 收口前这两处各写了一份近乎逐行重复的 .scrim / .modal / .modal-head / .close-btn / .modal-foot
  // (约 45 行 × 2),只差卡片宽度和 body 的内边距。
  //
  // DOM 结构:scrim > modal > header + form(modal-body + modal-foot)。
  // form 包住 body 和 foot 是刻意的 —— 底栏那个 type="submit" 靠它提交。
  //
  // ⚠️ 2026-10-01 起 DOM **不再**与收口前逐字相同:给 scrim / modal 补了 a11y 属性
  // (role / aria-modal / aria-label / tabindex + 键盘处理器)。属性不参与渲染,外观零变化。
  import Icon from '$lib/components/icons/Icon.svelte';

  let {
    open = false,
    title = '',
    width = 480,
    onClose,
    onSubmit,
    body,
    foot
  }: {
    open?: boolean;
    title?: string;
    /** 卡片宽度(px)。 */
    width?: number;
    onClose?: () => void;
    /** 挂在内部 <form> 上;调用方负责 event.preventDefault()。 */
    onSubmit?: (event: SubmitEvent) => void;
    body?: import('svelte').Snippet;
    foot?: import('svelte').Snippet;
  } = $props();
</script>

<!-- Esc 关闭。收口前两个调用方(CreateProjectModal / CreateDepartmentModal)各挂了一份一模一样的
     window keydown 监听(约 10 行 × 2),2026-09-30 挪进外壳,与 Modal.svelte 的做法对齐。
     保留 preventDefault —— 原来那两份都调了,去掉会改变 Escape 在输入框里的行为。 -->
<svelte:window onkeydown={(event) => { if (open && event.key === 'Escape') { event.preventDefault(); onClose?.(); } }} />

{#if open}
  <!-- ⚠️ dialog 角色属于**卡片**,不属于遮罩(原来挂在遮罩上,屏幕阅读器会把遮罩念成对话框)。
       遮罩因此退成 role="presentation"。两个 onkeydown 都**刻意放行 Escape** ——
       让它冒泡到上面那个 <svelte:window>,否则「焦点在弹窗里时按 Esc 关不掉」
       (Modal.svelte 卡片上那句无差别的 stopPropagation 就有这个毛病,这里不照抄)。
       Enter/Space 的 guard 是必要的:焦点在卡片上时按 Enter 不该把弹窗关掉。 -->
  <div
    class="scrim"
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
      class="modal"
      role="dialog"
      aria-modal="true"
      aria-label={title}
      tabindex="-1"
      style="--sheet-width: {width}px"
      onclick={(event) => event.stopPropagation()}
      onkeydown={(event) => {
        if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
          event.stopPropagation();
        }
      }}
    >
      <header class="modal-head">
        <h2>{title}</h2>
        <button class="close-btn" type="button" onclick={() => onClose?.()} aria-label="关闭">
          <Icon name="close" size={16} />
        </button>
      </header>

      <form onsubmit={onSubmit}>
        <div class="modal-body">{@render body?.()}</div>
        <footer class="modal-foot">{@render foot?.()}</footer>
      </form>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed; inset: 0; z-index: 1000;
    background: var(--color-scrim);
    display: grid; place-items: center;
    padding: 24px;
    animation: scrim-in 120ms ease-out;
  }
  @keyframes scrim-in { from { opacity: 0 } to { opacity: 1 } }

  .modal {
    width: min(var(--sheet-width, 480px), 100%);
    /* 收口前只有 CreateProjectModal 有 max-height,部门弹窗没有 —— 现在都带上(内容少时是空操作)。 */
    max-height: calc(100vh - 48px);
    background: var(--color-surface);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-modal);
    display: flex; flex-direction: column;
    overflow: hidden;
    animation: modal-in 140ms cubic-bezier(.16,.84,.44,1);
  }
  @keyframes modal-in { from { transform: scale(.96); opacity: 0 } to { transform: scale(1); opacity: 1 } }

  .modal-head {
    display: flex; align-items: center; justify-content: space-between;
    padding: 14px 18px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .modal-head h2 { margin: 0; font-size: 14px; font-weight: 500; }
  .close-btn {
    display: inline-grid; place-items: center;
    width: 28px; height: 28px; padding: 0;
    border: 0; background: transparent; color: var(--color-text-muted);
    border-radius: var(--radius-sm); cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  .close-btn:hover { background: var(--color-hover); color: var(--color-text); }

  /* 收口前:CreateProjectModal 的 body 是 grid gap:20px,CreateDepartmentModal 是裸 padding。
     现在统一 —— body 只有一个子元素时,grid + gap 与 block 渲染完全一致。 */
  .modal-body { overflow-y: auto; padding: 18px; display: grid; gap: 20px; }
  .modal-foot {
    display: flex; justify-content: flex-end; gap: 8px;
    padding: 12px 18px;
  }
</style>
