<script lang="ts">
  // 优先级徽章:urgent/high/medium/low/none 分色背景 + dot。
  const labels: Record<string, string> = { urgent: '紧急', high: '高', medium: '中', low: '低', none: '无' };

  let { priority }: { priority: string } = $props();

  const key = $derived(priority in labels ? priority : 'none');
</script>

<span class={`chip priority-chip p-${key}`}><i class="dot"></i>{labels[key]}</span>

<style>
  .chip {
    display: inline-flex; align-items: center; gap: 6px;
    padding: 2px 8px; border-radius: 999px; font-size: 12px; white-space: nowrap;
  }
  .chip .dot { width: 7px; height: 7px; border-radius: 50%; background: currentColor; }

  .p-urgent { background: color-mix(in srgb, var(--priority-urgent) 15%, transparent); color: var(--priority-urgent); }
  .p-high { background: color-mix(in srgb, var(--priority-high) 15%, transparent); color: var(--priority-high); }
  .p-medium { background: var(--color-hover); color: var(--color-text-secondary); }
  .p-low, .p-none { background: var(--color-hover); color: var(--color-text-muted); }
</style>
