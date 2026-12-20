<script lang="ts">
  // 通用自定义下拉选择:不依赖原生 <select>,按项目风格渲染触发框 + 浮层面板。
  // 单选语义,选中即触发 onselect 并收起。面板 fixed 定位,可在 Modal 内使用不被裁剪。
  // 选项内容通过 `option` snippet 定制(如状态彩色胶囊、任务编号+标题等),默认渲染 label。
  import type { Snippet } from 'svelte';

  interface Option {
    value: string;
    label?: string;
    category?: string;
  }

  interface Props {
    value: string;
    options: Option[];
    onselect: (value: string) => void;
    placeholder?: string;
    disabled?: boolean;
    ariaLabel?: string;
    option?: Snippet<[{ option: Option; selected: boolean }]>;
    // 触发框内容,默认显示选中项 label;可 override(如状态彩色胶囊)
    trigger?: Snippet<[{ option: Option | null; open: boolean }]>;
    // 隐藏右侧箭头(用于已自带符号的 trigger,如状态胶囊)
    noChevron?: boolean;
    // 面板右对齐(锚定触发框右缘);属性面板等窄触发框适用
    align?: 'left' | 'right';
    // 虚线幽灵框:未展开时如按钮(可搭配 searchable),点击展开后变普通触发框
    ghost?: boolean;
    // 展开时顶部提供搜索过滤(依赖/挂靠任务较多时用)
    searchable?: boolean;
    // 搜索过滤函数,默认按 label 大小写不敏感匹配
    filter?: (option: Option, keyword: string) => boolean;
    class?: string;
  }

  let {
    value,
    options,
    onselect,
    placeholder = '选择',
    disabled = false,
    ariaLabel = '选择',
    option,
    trigger,
    noChevron = false,
    align = 'left',
    ghost = false,
    searchable = false,
    filter,
    class: className = ''
  }: Props = $props();

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLElement | null>(null);
  let open = $state(false);
  // 幽灵框展开态:进入搜索模式时触发框转为普通边框,同时聚焦搜索输入。
  let entered = $state(false);
  let keyword = $state('');
  let searchEl = $state<HTMLInputElement | null>(null);
  let panel = $state<{ top: string; bottom: string; left?: string; right?: string; width: string; minWidth: string; maxWidth: string; maxHeight: string } | null>(null);

  const selected = $derived(options.find((item) => item.value === value) ?? null);
  // 「未关联/未分配」等空值占位:未选中或选中的是空字符串时,触发框文字用浅色弱化。
  const isEmpty = $derived(!selected || selected.value === '');

  const visibleOptions = $derived.by(() => {
    if (!searchable) return options;
    const needle = keyword.trim().toLowerCase();
    if (!needle) return options;
    const matcher = filter ?? ((item, kw) => (item.label ?? '').toLowerCase().includes(kw));
    return options.filter((item) => matcher(item, needle));
  });

  function toggle() {
    if (open) {
      open = false;
      entered = false;
      keyword = '';
      return;
    }
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    const spaceBelow = window.innerHeight - rect.bottom;
    const upward = spaceBelow < 220 && rect.top > spaceBelow;
    // 面板宽度 = fit-content 贴内容，但给一个独立最小宽（取触发框与 160px 的较大者）——
    // 太短（如 P0/P1 这种单选短选项）时浮层不至于挤成一条细线。
    const base = {
      top: upward ? '' : `${Math.round(rect.bottom + 6)}px`,
      bottom: upward ? `${Math.round(window.innerHeight - rect.top + 6)}px` : '',
      width: 'fit-content',
      minWidth: `${Math.max(Math.round(rect.width), 160)}px`,
      maxWidth: '320px',
      maxHeight: `${Math.min(upward ? rect.top - 12 : spaceBelow - 12, 280)}px`
    };
    const anchored = align === 'right' ? { right: `${Math.round(window.innerWidth - rect.right)}px` } : { left: `${Math.round(rect.left)}px` };
    panel = { ...base, ...anchored } as typeof panel;
    open = true;
    entered = true;
  }

  function pick(item: Option) {
    onselect(item.value);
    open = false;
    entered = false;
    keyword = '';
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
    // 仅当滚动发生在面板外(页面滚动)时收起;面板内部滚动翻选项不关闭。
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
  // 展开且可搜索时自动聚焦搜索框。
  $effect(() => {
    if (open && searchable) {
      searchEl?.focus();
    }
  });
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<button
  type="button"
  class={`dd-trigger ${className}`}
  class:open
  class:ghost
  bind:this={triggerEl}
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-label={ariaLabel}
  disabled={disabled}
  onclick={toggle}
>
  {#if trigger}
    {@render trigger({ option: selected, open })}
    {#if !noChevron}<span class="dd-chevron" class:open aria-hidden="true"></span>{/if}
  {:else}
    <span class="dd-trigger-text" class:empty={isEmpty}>{selected?.label ?? placeholder}</span>
    <span class="dd-chevron" class:open aria-hidden="true"></span>
  {/if}
</button>

{#if open && panel}
  <!-- 面板里点**空白处**(6px padding / 「暂无选项」那行)时,取消这次 click 的默认动作。
       原因:.dd-panel 是触发按钮的兄弟节点,而整个 Dropdown 常常被包在 <label> 里 ——
       <button> 是 labelable element,会变成那个 <label> 的关联控件;label 的 activation
       behavior 会把「落在非交互后代上」的 click **转发**一次给关联控件,于是 toggle()
       在面板已打开的状态下又跑一遍,把面板关掉了。
       ⚠️ 用 preventDefault,**不要**用 stopPropagation —— label 的 activation behavior 是按
       「事件路径」(dispatch 开始时算好的祖先链)走的,**不受冒泡中断影响**。
       2026-10-01 实测四种改法(点面板 padding 后触发按钮被点了几次):
         不处理 → 2 次(bug) ; stopPropagation → 2 次(**无效**) ;
         preventDefault → 1 次(✓) ; 两者都加 → 1 次(✓)
       还要注意别写成「preventDefault 在选项按钮之前跑」—— 监听器是冒泡阶段,选项自己的
       onclick(pick)先执行,这里只负责掐掉 label 的转发。面板内的搜索框照常可聚焦(已实测)。
       下面三条 a11y 规则在这里是**假阳性**:这个 onclick 不改变任何状态、不是「交互」,
       所以既不需要 tabindex,也不需要键盘处理函数。
       ⚠️ 规则名之间**必须用逗号分隔**(Svelte 5 的 runes 模式要求)。
       写成空格分隔是 Svelte 4 的老写法,在 5 里会**静默截断**:只认第一个规则名,
       后面的全被当成说明文字,连「未知规则名」都不报 —— 于是警告照旧留着。
       源码:svelte/src/compiler/utils/extract_svelte_ignore.js:38-63
       (`if (!match[2]) break;` —— 读不到逗号就停止解析,注释里那句
       "Warnings have to be separated by commas" 就是它)。
       实测:空格分隔 3 条 → 剩 2 条警告;逗号分隔 3 条 → 0 条。
       注:与元素之间隔一条普通注释**不影响**生效(已实测,那是误传)。 -->
  <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role,a11y_interactive_supports_focus,a11y_click_events_have_key_events -->
  <div class="dd-panel" bind:this={panelEl} role="listbox" aria-label={ariaLabel} onclick={(event) => event.preventDefault()} style={`top:${panel.top};bottom:${panel.bottom};${panel.left ? `left:${panel.left};` : `right:${panel.right};`}width:${panel.width};min-width:${panel.minWidth};max-width:${panel.maxWidth};max-height:${panel.maxHeight}`}>
    {#if searchable}
      <div class="dd-search">
        <input
          type="text"
          bind:value={keyword}
          bind:this={searchEl}
          placeholder="输入关键词搜索…"
          aria-label="搜索选项"
          onkeydown={(e) => {
            if (e.key === 'Enter') e.preventDefault();
            if (e.key === 'Escape') { e.stopPropagation(); }
          }}
        />
      </div>
    {/if}
    {#if !visibleOptions.length}
      <div class="dd-empty">{options.length ? '没有匹配的选项' : '暂无选项'}</div>
    {:else}
      {#each visibleOptions as item (item.value)}
        <button
          type="button"
          class="dd-option"
          class:selected={item.value === value}
          role="option"
          aria-selected={item.value === value}
          onclick={() => pick(item)}
        >
          {#if option}
            {@render option({ option: item, selected: item.value === value })}
          {:else}
            {item.label}
          {/if}
        </button>
      {/each}
    {/if}
  </div>
{/if}

<style>
  .dd-trigger {
    display: inline-flex; align-items: center; gap: 8px;
    min-height: 36px; padding: 6px 10px;
    border: 1px solid transparent; border-radius: var(--radius-md);
    background: transparent; color: var(--color-text);
    font-size: 13px; text-align: left; cursor: pointer;
    transition: border-color var(--transition-fast), background-color var(--transition-fast);
    white-space: nowrap;
  }
  .dd-trigger:hover:not(:disabled), .dd-trigger.open {
    border-color: var(--color-border);
    background: var(--color-surface);
  }
  .dd-trigger:disabled { opacity: 0.55; cursor: not-allowed; }
  .dd-trigger-text { flex: 1; overflow: hidden; text-overflow: ellipsis; }
  .dd-trigger-text.empty { color: var(--color-text-muted); }

  .dd-chevron {
    flex: none; width: 8px; height: 8px;
    border-right: 1.5px solid var(--color-text-muted);
    border-bottom: 1.5px solid var(--color-text-muted);
    transform: rotate(45deg) translateY(-2px);
    transition: transform var(--transition-fast), border-color var(--transition-fast);
  }
  .dd-trigger:hover .dd-chevron, .dd-trigger.open .dd-chevron { border-color: var(--color-text-secondary); }
  .dd-chevron.open { transform: rotate(225deg) translateY(-1px); }

  /* 筛选栏/表单变体:带边框触发框,与 field 同一视觉(sunken 底,标准档 36px); small 为紧凑档(32px) */
  .dd-trigger.boxed {
    width: 100%;
    border-color: var(--color-border);
    background: var(--color-surface-sunken);
  }
  .dd-trigger.boxed:hover:not(:disabled), .dd-trigger.boxed.open {
    border-color: var(--color-border-strong);
    background: var(--color-surface-sunken);
  }
  .dd-trigger.boxed.small { min-height: 32px; padding: 5px 8px; gap: 6px; font-size: 12px; }

  /* 行内角色胶囊变体:与只读徽章同高(24px)同圆角,常驻细描边表示可点击;
     hover/open 只加深描边,不再铺 surface 白底,避免白块浮在 hover 行上(成员行角色切换) */
  .dd-trigger.compact { min-height: 24px; height: 24px; padding: 0 8px; gap: 6px; font-size: 12px; border-radius: var(--radius-sm); border-color: var(--color-border); }
  .dd-trigger.compact:hover:not(:disabled), .dd-trigger.compact.open { border-color: var(--color-border-strong); background: transparent; }

  /* 虚线幽灵框:未展开时如虚线按钮,展开(搜索)后转实线触发框 */
  .dd-trigger.ghost {
    border-style: dashed; border-color: var(--color-border);
    color: var(--color-text-muted); justify-content: center;
    font-weight: 400; font-size: 12.5px;
  }
  .dd-trigger.ghost:hover:not(:disabled) {
    color: var(--color-primary-strong); border-color: var(--color-primary);
    background: transparent;
  }
  .dd-trigger.ghost.open { border-style: solid; border-color: var(--color-primary); background: var(--color-surface); color: var(--color-text); }

  .dd-panel {
    position: fixed; z-index: 1100; overflow-y: auto; padding: 6px;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md); box-shadow: var(--shadow-popover);
  }
  .dd-search { padding: 4px; border-bottom: 1px solid var(--color-border-weak); margin-bottom: 4px; }
  .dd-search input {
    width: 100%; padding: 5px 8px; box-sizing: border-box;
    border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface-sunken); color: var(--color-text); font-size: 12.5px;
  }
  .dd-search input:focus { border-color: var(--color-primary); outline: none; }
  .dd-option {
    display: flex; align-items: center; gap: 8px; width: 100%;
    padding: 7px 10px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text); font-size: 13px;
    text-align: left; cursor: pointer; min-width: 0;
    white-space: nowrap;
  }
  .dd-option:hover { background: var(--color-primary-soft); }
  .dd-option.selected { background: var(--color-primary-soft); }
  .dd-empty { padding: 10px; color: var(--color-text-muted); font-size: 13px; }
</style>
