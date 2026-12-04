<script lang="ts">
  // 独立操作菜单:三点 icon 触发,fixed 紧凑下拉面板(宽度仅容纳菜单项)。
  // 与通用 Dropdown(字段选择语义)分开,专用于「更多操作」类命令入口。
  import type { Snippet } from 'svelte';

  interface Action {
    value: string;
    label?: string;
    danger?: boolean;
  }

  let {
    actions = [] as Action[],
    onselect,
    ariaLabel = '更多操作',
    disabled = false,
    panelWidth = 150,
    title,
    action,
    trigger
  }: {
    actions: Action[];
    onselect: (value: string) => void;
    ariaLabel?: string;
    disabled?: boolean;
    panelWidth?: number;
    title?: string;
    // 自定义菜单项内容(默认渲染 label,危险项红色)
    action?: Snippet<[{ action: Action }]>;
    // 自定义触发按钮内容(默认渲染三点 icon)
    trigger?: Snippet<[{ open: boolean }]>;
  } = $props();

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLElement | null>(null);
  let open = $state(false);
  let panel = $state<{ top: string; bottom: string; right: string } | null>(null);

  function toggle() {
    if (open) {
      open = false;
      return;
    }
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    const spaceBelow = window.innerHeight - rect.bottom;
    const upward = spaceBelow < 160 && rect.top > spaceBelow;
    panel = {
      top: upward ? '' : `${Math.round(rect.bottom + 4)}px`,
      bottom: upward ? `${Math.round(window.innerHeight - rect.top + 4)}px` : '',
      right: `${Math.round(window.innerWidth - rect.right)}px`
    };
    open = true;
  }

  function pick(action: Action) {
    onselect(action.value);
    open = false;
  }

  function onWindowPointerDown(event: MouseEvent) {
    if (!open) return;
    const target = event.target as Node;
    if (triggerEl?.contains(target) || panelEl?.contains(target)) return;
    open = false;
  }
  function onWindowKeydown(event: KeyboardEvent) {
    if (open && event.key === 'Escape') open = false;
  }
  $effect(() => {
    if (!open) return;
    // 页面滚动时收起(fixed 面板不跟随),面板内部滚动不受影响。
    const close = (event: Event) => {
      const target = event.target as Node | null;
      if (panelEl?.contains(target)) return;
      open = false;
    };
    window.addEventListener('scroll', close, true);
    window.addEventListener('resize', close);
    return () => {
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
    };
  });
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<button
  type="button"
  class="am-trigger"
  class:open
  bind:this={triggerEl}
  aria-haspopup="menu"
  aria-expanded={open}
  aria-label={ariaLabel}
  disabled={disabled}
  onclick={toggle}
>
  {#if trigger}
    {@render trigger({ open })}
  {:else}
    <svg class="am-dots" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="5" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="12" cy="19" r="1"/></svg>
  {/if}
</button>

{#if open && panel}
  <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
  <div class="am-panel" bind:this={panelEl} role="menu" aria-label={ariaLabel} title={title} style={`top:${panel.top};bottom:${panel.bottom};right:${panel.right};width:${panelWidth}px`}>
    {#each actions as act (act.value)}
      <button
        type="button"
        class="am-item"
        class:danger={act.danger}
        role="menuitem"
        onclick={() => pick(act)}
      >
        {#if action}
          {@render action({ action: act })}
        {:else}
          {act.label ?? act.value}
        {/if}
      </button>
    {/each}
  </div>
{/if}

<style>
  .am-trigger {
    display: inline-flex; align-items: center; justify-content: center;
    width: 28px; height: 28px; padding: 0;
    border: 1px solid transparent; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
  }
  .am-trigger:hover:not(:disabled), .am-trigger.open {
    color: var(--color-text); background: var(--color-hover); border-color: var(--color-border-weak);
  }
  .am-trigger:disabled { opacity: 0.5; cursor: not-allowed; }
  .am-dots { width: 16px; height: 16px; display: block; }

  .am-panel {
    position: fixed; z-index: 1100; padding: 5px;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md); box-shadow: var(--shadow-popover);
  }
  .am-item {
    display: flex; align-items: center;
    width: 100%; padding: 7px 12px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text); font-size: 13px; text-align: left; cursor: pointer;
    white-space: nowrap;
  }
  .am-item:hover { background: var(--color-primary-soft); }
  .am-item.danger { color: var(--color-danger); }
  .am-item.danger:hover { background: color-mix(in srgb, var(--color-danger) 12%, transparent); }
</style>