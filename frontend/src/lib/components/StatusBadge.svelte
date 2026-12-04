<script lang="ts">
  // 状态胶囊:5 态着色(todo/active/review/done/canceled),未知回落为 todo。
  // `static` = 只读展示(任务标题下方 / 文档关联任务条目等) ⇒ 描边样式,区别于可切换的实心 pill。
  let {
    name,
    category = null,
    static: isStatic = false
  }: { name: string; category?: string | null; static?: boolean } = $props();

  const key = $derived(
    category === 'active' || category === 'review' || category === 'done' || category === 'canceled'
      ? category
      : 'todo'
  );
</script>

<span class={`chip status-chip cat-${key}`} class:static={isStatic}><i class="dot"></i>{name}</span>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 9px;
    border-radius: 999px;
    background: var(--color-hover);
    color: var(--color-text-secondary);
    font-size: 12px;
    white-space: nowrap;
  }
  .chip .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--color-text-muted); }

  .cat-todo { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .cat-todo .dot { background: var(--color-warning); }

  .cat-active { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .cat-active .dot { background: var(--color-primary); }

  .cat-review { background: color-mix(in srgb, var(--status-review) 15%, transparent); color: var(--status-review); }
  .cat-review .dot { background: var(--status-review); }

  .cat-done { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); }
  .cat-done .dot { background: var(--color-success); }

  .cat-canceled { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .cat-canceled .dot { background: var(--color-danger); }

  /* 只读展示：透明底 + 状态色描边 —— 和可切换的实心 pill 明显区分。
     ⚠️ `.cat-*` 已经给了 `color`，这里只盖 `background` / 加 `border`（保持状态色可读）。 */
  .chip.static {
    background: transparent;
    border: 1px solid color-mix(in srgb, currentColor 45%, transparent);
  }
</style>
