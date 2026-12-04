<script lang="ts">
  // 标签选择器(Notion 风格):chips 靠右展示;「＋ 添加」触发 fixed popover,
  // 内嵌输入框(回车/失焦新增)与项目已有标签建议(点击直接挂载),不撑大所在行。
  import LabelPill from '$lib/components/LabelPill.svelte';
  import type { LabelView } from '$lib/api/types';

  interface Props {
    // 项目全部标签(建议源)
    labels: LabelView[];
    // 当前任务已挂标签
    attached: LabelView[];
    busy?: boolean;
    // 新增/复用标签;返回 true 表示成功(组件随即收起 popover)
    onadd: (name: string) => Promise<boolean> | boolean;
    onremove: (labelId: string) => void;
    ariaLabel?: string;
    align?: 'left' | 'right';
  }

  let { labels, attached, busy = false, onadd, onremove, ariaLabel = '标签选择', align = 'left' }: Props = $props();

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLElement | null>(null);
  let open = $state(false);
  let input = $state('');
  let panel = $state<{ top: string; bottom: string; left?: string; right?: string; width: string; maxHeight: string } | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);

  // 未挂载的已有标签,按当前输入过滤
  const suggestions = $derived.by(() => {
    const needle = input.trim().toLowerCase();
    return labels.filter((label) => !attached.some((item) => item.id === label.id) && (!needle || label.name.toLowerCase().includes(needle)));
  });
  const exactExists = $derived(labels.some((label) => label.name === input.trim()));

  function toggle() {
    if (open) {
      open = false;
      return;
    }
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    const spaceBelow = window.innerHeight - rect.bottom;
    const upward = spaceBelow < 260 && rect.top > spaceBelow;
    const base = {
      top: upward ? '' : `${Math.round(rect.bottom + 6)}px`,
      bottom: upward ? `${Math.round(window.innerHeight - rect.top + 6)}px` : '',
      width: `${Math.max(Math.round(rect.width), 200)}px`,
      maxHeight: `${Math.min(upward ? rect.top - 12 : spaceBelow - 12, 260)}px`
    };
    const anchored = align === 'right' ? { right: `${Math.round(window.innerWidth - rect.right)}px` } : { left: `${Math.round(rect.left)}px` };
    panel = { ...base, ...anchored } as typeof panel;
    open = true;
  }

  $effect(() => {
    if (open) inputEl?.focus();
  });

  async function commit() {
    const name = input.trim();
    if (!name || busy) return;
    const ok = await onadd(name);
    if (ok) {
      input = '';
      open = false;
    }
  }

  async function pick(name: string) {
    if (busy) return;
    const ok = await onadd(name);
    if (ok) {
      input = '';
      open = false;
    }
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
    // 仅当滚动发生在面板外(页面滚动)时收起;面板内部滚动(建议列表)不关闭。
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

<div class="lp-root">
  {#if attached.length}
    <div class="lp-chips">
      {#each attached as label (label.id)}
        <LabelPill name={label.name} onremove={busy ? undefined : () => onremove(label.id)} />
      {/each}
    </div>
  {/if}
  <button type="button" class="lp-add" bind:this={triggerEl} aria-haspopup="dialog" aria-expanded={open} aria-label={ariaLabel} onclick={toggle}>
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
    <span>添加</span>
  </button>
</div>

{#if open && panel}
  <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
  <div class="lp-panel" bind:this={panelEl} role="dialog" aria-label={ariaLabel} style={`top:${panel.top};bottom:${panel.bottom};${panel.left ? `left:${panel.left};` : `right:${panel.right};`}width:${panel.width};max-height:${panel.maxHeight}`}>
    <input
      type="text"
      bind:value={input}
      bind:this={inputEl}
      placeholder="输入标签名,回车添加"
      aria-label="新标签名称"
      onkeydown={(e) => {
        if (e.key === 'Enter') { e.preventDefault(); void commit(); }
        if (e.key === 'Escape') e.stopPropagation();
      }}
      onblur={() => void commit()}
    />
    {#if suggestions.length}
      <div class="lp-suggest">
        {#each suggestions as label (label.id)}
          <button type="button" class="lp-suggest-item" onclick={() => void pick(label.name)}>
            <span class="lp-suggest-color" style="--c: {label.name}" data-color={label.name}></span>
            {label.name}
          </button>
        {/each}
      </div>
    {:else if input.trim() && !exactExists}
      <div class="lp-suggest-empty">按回车新建标签「{input.trim()}」</div>
    {/if}
  </div>
{/if}

<style>
  .lp-root { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; justify-content: flex-end; min-width: 0; }
  .lp-chips { display: inline-flex; flex-wrap: wrap; gap: 6px; }

  .lp-add {
    display: inline-flex; align-items: center; gap: 4px;
    padding: 2px 8px; border: 1px solid transparent; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); font-size: 12px; cursor: pointer;
    transition: color var(--transition-fast), border-color var(--transition-fast), background-color var(--transition-fast);
  }
  .lp-add:hover { color: var(--color-primary-strong); border-color: var(--color-border); background: var(--color-surface); }
  .lp-add svg { width: 12px; height: 12px; }

  .lp-panel {
    position: fixed; z-index: 1100; overflow-y: auto; padding: 6px;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md); box-shadow: var(--shadow-popover);
  }
  .lp-panel input {
    width: 100%; box-sizing: border-box; padding: 5px 8px;
    border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface-sunken); color: var(--color-text); font-size: 12.5px;
  }
  .lp-panel input:focus { border-color: var(--color-primary); outline: none; }

  .lp-suggest { display: grid; gap: 2px; margin-top: 6px; }
  .lp-suggest-item {
    display: flex; align-items: center; gap: 8px;
    width: 100%; padding: 6px 8px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text); font-size: 12.5px; text-align: left; cursor: pointer;
  }
  .lp-suggest-item:hover { background: var(--color-primary-soft); }
  .lp-suggest-color { width: 9px; height: 9px; border-radius: 50%; background: var(--color-primary-soft); flex: none; }
  .lp-suggest-empty { padding: 8px; color: var(--color-text-muted); font-size: 12.5px; }
</style>
