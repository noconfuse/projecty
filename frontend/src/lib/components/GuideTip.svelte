<script lang="ts">
  // 右下角浮动提示卡片：比 toast 更醒目（可带操作按钮、不自动消失需手动关闭）。
  // 用于流程性引导（如"先配 SMTP → 再开邮箱开关"），不遮罩、不锁交互。
  // props: open / title / description / 可选 actionLabel + onAction / onClose
  import Icon, { type IconName } from './icons/Icon.svelte';
  let {
    open = false,
    title = '',
    description = '',
    actionLabel = '',
    icon = 'info',
    onAction,
    onClose,
  }: {
    open?: boolean;
    title?: string;
    description?: string;
    actionLabel?: string;
    icon?: IconName;
    onAction?: () => void;
    onClose?: () => void;
  } = $props();
</script>

{#if open}
  <div class="guide-tip" role="status">
    <div class="tip-head">
      <span class="tip-icon" aria-hidden="true"><Icon name={icon} size={14} /></span>
      <strong>{title}</strong>
      <button class="tip-close" type="button" aria-label="关闭提示" onclick={() => onClose?.()}><Icon name="x" size={14} /></button>
    </div>
    {#if description}
      <p class="tip-desc">{description}</p>
    {/if}
    {#if actionLabel && onAction}
      <button class="btn btn-primary btn-sm tip-action" type="button" onclick={onAction}>{actionLabel}</button>
    {/if}
  </div>
{/if}

<style>
  .guide-tip {
    position: fixed;
    right: 20px;
    bottom: 20px;
    z-index: 1500;
    width: min(320px, calc(100vw - 40px));
    padding: 12px 14px;
   
    border-radius: var(--radius-md);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-popover);
    display: grid;
    gap: 8px;
    animation: tip-in 180ms ease-out;
  }
  @keyframes tip-in {
    from { opacity: 0; transform: translateY(8px); }
    to   { opacity: 1; transform: translateY(0); }
  }
  .tip-head {
    display: flex; align-items: center; gap: 8px; min-width: 0;
  }
  .tip-icon {
    flex: none; width: 24px; height: 24px; border-radius: 50%;
    display: inline-flex; align-items: center; justify-content: center;
    background: color-mix(in srgb, var(--color-primary) 14%, transparent);
    color: var(--color-primary-strong); font-size: 12px; font-weight: 600;
  }
  .tip-head strong { font-size: 13px; }
  .tip-close {
    margin-left: auto; flex: none;
    border: 0; background: transparent; padding: 0 2px; line-height: 1;
    font-size: 16px; color: var(--color-text-muted); cursor: pointer;
  }
  .tip-close:hover { color: var(--color-text); }
  .tip-desc { margin: 0; font-size: 12.5px; color: var(--color-text-secondary); line-height: 1.6; }
  .tip-action { justify-self: start; }
</style>