<script lang="ts">
  // 统一空状态:页面级(带边框盒子) / 行内级(inline, 无框)。
  // 极简:icon + title + 可选 hint(一行说明,新手引导用) + 可选 action。
  // ⚠️ 动作有两种写法:**单个**用 actionHref/actionLabel/onAction;**多个**用 actions。
  //    两者同时给时以 actions 为准(单动作是它的简写,不是并列关系)。
  let {
    title,
    hint,
    icon,
    actionHref,
    actionLabel,
    onAction,
    actions,
    layout = 'boxed',
    size = 'md'
  }: {
    title: string;
    hint?: string;
    icon?: 'inbox' | 'folder' | 'clipboard' | 'search' | 'bell' | 'key' | 'log' | 'settings' | 'chart';
    actionHref?: string;
    actionLabel?: string;
    onAction?: () => void;
    /** 需要给用户**两条出路**时用它(如「暂无权限」→ 回首页 / 去搜索)。 */
    actions?: { label: string; href?: string; onAction?: () => void }[];
    /** `plain` = 不画虚线框、左对齐、占位大小交给调用方（页面级「暂无权限」用）。
     *  默认 `boxed` 的观感保持不变。 */
    layout?: 'boxed' | 'plain';
    size?: 'sm' | 'md' | 'lg';
  } = $props();

  const icons: Record<string, string> = {
    inbox: '<path d="M22 12h-6l-2 3h-4l-2-3H2"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>',
    folder: '<path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.93a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
    clipboard: '<rect width="8" height="4" x="8" y="2" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>',
    search: '<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>',
    bell: '<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>',
    key: '<circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/>',
    log: '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/><path d="M8 13h8M8 17h5"/>',
    chart: '<line x1="18" y1="20" x2="18" y2="10"/><line x1="12" y1="20" x2="12" y2="4"/><line x1="6" y1="20" x2="6" y2="14"/>',
    settings: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2Z"/><circle cx="12" cy="12" r="3"/>'
  };
</script>

{#if size === 'sm'}
  <p class="empty-inline">{title}</p>
{:else}
  <div class={`empty-state empty-state-${size}${layout === 'plain' ? ' empty-plain' : ''}`}>
    {#if icon}<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{@html icons[icon] || icons.inbox}</svg>{/if}
    <strong>{title}</strong>
    {#if hint}<span class="hint">{hint}</span>{/if}
    {#if actions?.length}
      <div class="actions">
        {#each actions as a (a.label)}
          {#if a.href}
            <a class="btn btn-secondary btn-sm" href={a.href}>{a.label}</a>
          {:else}
            <button class="btn btn-secondary btn-sm" type="button" onclick={a.onAction}>{a.label}</button>
          {/if}
        {/each}
      </div>
    {:else if actionHref && actionLabel}
      <a
        class="btn btn-secondary btn-sm"
        href={actionHref}
        target={actionHref.startsWith('http') ? '_blank' : undefined}
        rel={actionHref.startsWith('http') ? 'noopener noreferrer' : undefined}
      >{actionLabel}</a>
    {:else if onAction && actionLabel}
      <button class="btn btn-secondary btn-sm" type="button" onclick={onAction}>{actionLabel}</button>
    {/if}
  </div>
{/if}

<style>
  .empty-inline { text-align: center; padding: 16px 0; color: var(--color-text-muted); font-size: 13px; margin: 0; }

  .empty-state {
    display: grid; justify-items: center; align-content: center;
    gap: 6px; text-align: center; color: var(--color-text-muted);
    border: 1px dashed var(--color-border); border-radius: var(--radius-md);
  }
  .empty-state strong { color: var(--color-text-muted); font-weight: 500; font-size: 13px; }
  .empty-state .hint { font-size: 12px; color: var(--color-text-muted); line-height: 1.5; max-width: 320px; opacity: 0.75; }
  .empty-state .icon { width: 28px; height: 28px; color: var(--color-text-muted); opacity: 0.45; }
  .empty-state-md { min-height: 160px; padding: 20px; }
  .empty-state-lg { min-height: 220px; padding: 28px; }

  /* plain：不画框、左对齐、高度由调用方决定。用于「整页占位」这类**代替正文**的场景
     —— 画个虚线小方块缩在页面中间会很怪（用户 2026-10-08 明确否掉）。 */
  .empty-state.empty-plain {
    border: none; border-radius: 0;
    justify-items: start; align-content: start; text-align: left;
    min-height: 0; padding: 0; gap: 10px;
  }
  .empty-state.empty-plain .icon { width: 40px; height: 40px; opacity: 0.5; }
  .empty-state.empty-plain strong { font-size: 20px; font-weight: 600; color: var(--color-text); }
  .empty-state.empty-plain .hint { font-size: 14px; max-width: 560px; opacity: 1; line-height: 1.6; }
  .empty-state.empty-plain .actions { justify-content: flex-start; margin-top: 6px; }
  .empty-state .actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin-top: 2px; }
</style>
