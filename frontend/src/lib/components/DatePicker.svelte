<script lang="ts">
  // Notion 风格日期时间选择器:触发框 + fixed 日历面板(年月切换/日期网格/时间选择/今天与清除)。
  // 值类型为 ISO 字符串或 null,onchange 回调 ISO(本地时区表示)或 null;withTime=false 时为 YYYY-MM-DD。
  // 面板 fixed 定位可在 Modal 内使用。
  let {
    value,
    onchange,
    placeholder = '选择日期',
    ariaLabel = '选择日期',
    disabled = false,
    // 面板右对齐(属性面板等靠右值区域适用)
    align = 'left',
    // 是否可选时间;false 时隐藏时间部分,且点中日历日/「今天」即确认关闭,无需再点「确定」
    withTime = true,
    class: className = ''
  }: {
    value: string | null;
    onchange: (iso: string | null) => void;
    placeholder?: string;
    ariaLabel?: string;
    disabled?: boolean;
    align?: 'left' | 'right';
    withTime?: boolean;
    class?: string;
  } = $props();

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLElement | null>(null);
  let open = $state(false);
  let panel = $state<{ top: string; bottom: string; left?: string; right?: string } | null>(null);

  // 当前值拆解;纯日期(YYYY-MM-DD)按本地零点解析,避免按 UTC 解析在负时区偏一天
  const valueDate = $derived.by(() => {
    if (!value) return null;
    const dateOnly = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
    return dateOnly ? new Date(Number(dateOnly[1]), Number(dateOnly[2]) - 1, Number(dateOnly[3])) : new Date(value);
  });
  // 视图状态:当前显示的年份/月份,以及正在编辑的日期/时分(未确认前暂存)
  let viewYear = $state(new Date().getFullYear());
  let viewMonth = $state(new Date().getMonth());
  let draft = $state<{ y: number; m: number; d: number; hh: number; mm: number } | null>(null);

  const pad2 = (n: number) => String(n).padStart(2, '0');
  const pad4 = (n: number) => String(n).padStart(4, '0');

  const weekdayNames = ['日', '一', '二', '三', '四', '五', '六'];
  const monthNames = ['1月', '2月', '3月', '4月', '5月', '6月', '7月', '8月', '9月', '10月', '11月', '12月'];

  function isoFrom(y: number, m: number, d: number, hh: number, mm: number): string {
    return `${pad4(y)}-${pad2(m + 1)}-${pad2(d)}T${pad2(hh)}:${pad2(mm)}`;
  }

  // 当月首日是星期几、共几天
  const firstWeekday = $derived(new Date(viewYear, viewMonth, 1).getDay());
  const daysInMonth = $derived(new Date(viewYear, viewMonth + 1, 0).getDate());
  const cells = $derived(() => {
    const arr: (number | null)[] = [];
    for (let i = 0; i < firstWeekday; i++) arr.push(null);
    for (let d = 1; d <= daysInMonth; d++) arr.push(d);
    return arr;
  });

  // 展示文本
  const displayText = $derived.by(() => {
    const v = draft ?? (valueDate ? { y: valueDate.getFullYear(), m: valueDate.getMonth(), d: valueDate.getDate(), hh: valueDate.getHours(), mm: valueDate.getMinutes() } : null);
    if (!v) return '';
    const datePart = `${pad4(v.y)}-${pad2(v.m + 1)}-${pad2(v.d)}`;
    return withTime ? `${datePart} ${pad2(v.hh)}:${pad2(v.mm)}` : datePart;
  });

  function toggle() {
    if (open) {
      open = false;
      return;
    }
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    const spaceBelow = window.innerHeight - rect.bottom;
    const upward = spaceBelow < 380 && rect.top > spaceBelow;
    const base = {
      top: upward ? '' : `${Math.round(rect.bottom + 6)}px`,
      bottom: upward ? `${Math.round(window.innerHeight - rect.top + 6)}px` : ''
    };
    const anchored = align === 'right' ? { right: `${Math.round(window.innerWidth - rect.right)}px` } : { left: `${Math.round(rect.left)}px` };
    panel = { ...base, ...anchored } as typeof panel;
    // 打开时同步视图到当前值
    const cur = valueDate;
    viewYear = cur?.getFullYear() ?? viewYear;
    viewMonth = cur ? cur.getMonth() : viewMonth;
    draft = cur ? { y: cur.getFullYear(), m: cur.getMonth(), d: cur.getDate(), hh: cur.getHours(), mm: cur.getMinutes() } : null;
    open = true;
  }

  function prevMonth() {
    if (viewMonth === 0) { viewYear -= 1; viewMonth = 11; } else { viewMonth -= 1; }
  }
  function nextMonth() {
    if (viewMonth === 11) { viewYear += 1; viewMonth = 0; } else { viewMonth += 1; }
  }

  function pickDay(d: number) {
    const base = draft ?? { y: viewYear, m: viewMonth, d: 1, hh: 12, mm: 0 };
    draft = { y: viewYear, m: viewMonth, d, hh: base.hh, mm: base.mm };
    // 纯日期模式:点中日历日即确认关闭(与原生日期控件一致);带时间模式需再调时分,走「确定」提交
    if (!withTime) confirm();
  }

  function setTime(hh: number, mm: number) {
    const base = draft ?? { y: viewYear, m: viewMonth, d: 1, hh: 0, mm: 0 };
    draft = { y: base.y, m: base.m, d: base.d, hh, mm };
  }

  function confirm() {
    // 未点选日期(draft 为空)时直接关闭,避免「确定」看似无响应
    if (!draft) {
      open = false;
      return;
    }
    // 仅日期模式输出 YYYY-MM-DD,与后端日期字段口径一致
    onchange(withTime ? isoFrom(draft.y, draft.m, draft.d, draft.hh, draft.mm) : `${pad4(draft.y)}-${pad2(draft.m + 1)}-${pad2(draft.d)}`);
    open = false;
    draft = null;
  }

  function setToday() {
    const now = new Date();
    viewYear = now.getFullYear();
    viewMonth = now.getMonth();
    draft = { y: now.getFullYear(), m: now.getMonth(), d: now.getDate(), hh: now.getHours(), mm: now.getMinutes() };
    // 与 pickDay 同理:纯日期模式「今天」即确认
    if (!withTime) confirm();
  }

  function clear() {
    onchange(null);
    open = false;
    draft = null;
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
    // 仅当滚动发生在面板外(页面滚动)时收起;面板内部滚动(如日期网格)不关闭。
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
  class={`dp-trigger ${className}`}
  bind:this={triggerEl}
  aria-haspopup="dialog"
  aria-expanded={open}
  aria-label={ariaLabel}
  disabled={disabled}
  onclick={toggle}
>
  <svg class="dp-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="18" rx="2"/><path d="M16 2v4M8 2v4M3 10h18"/></svg>
  <span class="dp-text" class:empty={!displayText}>{displayText || placeholder}</span>
  {#if value != null}
    <span class="dp-clear" role="button" tabindex="0" aria-label="清除日期" onclick={(e) => { e.stopPropagation(); clear(); }} onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.stopPropagation(); clear(); } }}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
    </span>
  {/if}
  <span class="dd-chevron" class:open aria-hidden="true"></span>
</button>

{#if open && panel}
  <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
  <div class="dp-panel" bind:this={panelEl} role="dialog" aria-label={ariaLabel} style={`top:${panel.top};bottom:${panel.bottom};${panel.left ? `left:${panel.left};` : `right:${panel.right};`}`}>
    <div class="dp-head">
      <button type="button" class="dp-nav" aria-label="上个月" onclick={prevMonth}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>
      </button>
      <span class="dp-month">{viewYear} 年 {monthNames[viewMonth]}</span>
      <button type="button" class="dp-nav" aria-label="下个月" onclick={nextMonth}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>
      </button>
    </div>
    <div class="dp-week">
      {#each weekdayNames as w, i (i)}<span class="dp-week-name">{w}</span>{/each}
    </div>
    <div class="dp-grid">
      {#each cells() as day, i (i)}
        {#if day === null}
          <span class="dp-cell empty"></span>
        {:else}
          <button
            type="button"
            class="dp-cell"
            class:selected={draft?.y === viewYear && draft?.m === viewMonth && draft?.d === day}
            class:today={day === new Date().getDate() && viewYear === new Date().getFullYear() && viewMonth === new Date().getMonth()}
            onclick={() => pickDay(day)}
          >{day}</button>
        {/if}
      {/each}
    </div>
    {#if withTime}
      <div class="dp-time">
        <select aria-label="小时" value={draft?.hh ?? 0} onchange={(e) => setTime(Number((e.currentTarget as HTMLSelectElement).value), draft?.mm ?? 0)}>
          {#each Array.from({ length: 24 }, (_, h) => h) as h (h)}
            <option value={h}>{pad2(h)}</option>
          {/each}
        </select>
        <span class="dp-colon">:</span>
        <select aria-label="分钟" value={draft?.mm ?? 0} onchange={(e) => setTime(draft?.hh ?? 0, Number((e.currentTarget as HTMLSelectElement).value))}>
          {#each Array.from({ length: 60 }, (_, m) => m) as m (m)}
            <option value={m}>{pad2(m)}</option>
          {/each}
        </select>
      </div>
    {/if}
    <div class="dp-actions">
      <button type="button" class="dp-action" onclick={setToday}>今天</button>
      <span class="dp-spacer"></span>
      <button type="button" class="dp-action" onclick={clear}>清除</button>
      <button type="button" class="btn btn-primary btn-sm" onclick={confirm}>确定</button>
    </div>
  </div>
{/if}

<style>
  .dp-trigger {
    display: inline-flex; align-items: center; gap: 8px;
    min-height: 36px; padding: 6px 10px;
    border: 1px solid transparent; border-radius: var(--radius-md);
    background: transparent; color: var(--color-text);
    font-size: 13px; text-align: left; cursor: pointer;
    transition: border-color var(--transition-fast), background-color var(--transition-fast);
    white-space: nowrap;
  }
  .dp-trigger:hover:not(:disabled), .dp-trigger[aria-expanded='true'] {
    border-color: var(--color-border); background: var(--color-surface);
  }
  .dp-trigger:disabled { opacity: 0.55; cursor: not-allowed; }

  /* 筛选栏/表单变体:带边框触发框,与 field、Dropdown.boxed 同一视觉(sunken 底,标准档 36px) */
  .dp-trigger.boxed { width: 100%; min-height: 36px; border-color: var(--color-border); background: var(--color-surface-sunken); }
  .dp-trigger.boxed:hover:not(:disabled), .dp-trigger.boxed[aria-expanded='true'] {
    border-color: var(--color-border-strong); background: var(--color-surface-sunken);
  }

  .dp-icon { width: 14px; height: 14px; flex: none; color: var(--color-text-muted); }
  .dp-text { flex: 1; overflow: hidden; text-overflow: ellipsis; }
  .dp-text.empty { color: var(--color-text-muted); }
  .dp-clear {
    flex: none; display: inline-flex; align-items: center; justify-content: center;
    width: 16px; height: 16px; padding: 0; border: 0; border-radius: 4px;
    background: transparent; color: var(--color-text-muted); cursor: pointer;
  }
  .dp-clear:hover { background: var(--color-hover); color: var(--color-text); }
  .dp-clear svg { width: 12px; height: 12px; }

  .dd-chevron {
    flex: none; width: 8px; height: 8px;
    border-right: 1.5px solid var(--color-text-muted);
    border-bottom: 1.5px solid var(--color-text-muted);
    transform: rotate(45deg) translateY(-2px);
    transition: transform var(--transition-fast);
  }
  .dd-chevron.open { transform: rotate(225deg) translateY(-1px); }

  .dp-panel {
    position: fixed; z-index: 1100; width: 264px;
    padding: 10px; background: var(--color-surface-raised);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-popover);
  }

  .dp-head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 8px; }
  .dp-month { font-size: 13px; color: var(--color-text-secondary); font-weight: 500; }
  .dp-nav {
    display: inline-flex; align-items: center; justify-content: center;
    width: 24px; height: 24px; padding: 0; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); cursor: pointer;
  }
  .dp-nav:hover { background: var(--color-hover); color: var(--color-text); }
  .dp-nav svg { width: 14px; height: 14px; }

  .dp-week { display: grid; grid-template-columns: repeat(7, 1fr); gap: 2px; margin-bottom: 2px; }
  .dp-week-name { text-align: center; font-size: 11px; color: var(--color-text-muted); padding: 4px 0; }
  .dp-grid { display: grid; grid-template-columns: repeat(7, 1fr); gap: 2px; }
  .dp-cell {
    display: inline-flex; align-items: center; justify-content: center;
    height: 28px; padding: 0; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text); font-size: 12.5px; cursor: pointer;
  }
  .dp-cell:hover { background: var(--color-hover); }
  .dp-cell.empty { cursor: default; }
  .dp-cell.today { color: var(--color-primary-strong); font-weight: 600; }
  .dp-cell.selected { background: var(--color-primary-soft); color: var(--color-primary-strong); font-weight: 600; }

  .dp-time { display: flex; align-items: center; gap: 4px; margin-top: 10px; justify-content: flex-end; }
  .dp-time select {
    padding: 4px 6px; border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface-sunken); color: var(--color-text); font-size: 12.5px;
  }
  .dp-time .dp-colon { color: var(--color-text-muted); font-size: 12px; }

  .dp-actions { display: flex; align-items: center; gap: 6px; margin-top: 10px; }
  .dp-spacer { flex: 1; }
  .dp-action {
    padding: 3px 8px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); font-size: 12px; cursor: pointer;
  }
  .dp-action:hover { background: var(--color-hover); color: var(--color-text); }
</style>
