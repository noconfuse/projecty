<script lang="ts">
  // 周期状态徽章:planned 灰 / active 蓝 / closed 绿, 分色背景 + dot。
  import type { PeriodStatus } from '$lib/api/types';

  let { status }: { status: PeriodStatus } = $props();

  const label = $derived(status === 'active' ? '开启中' : status === 'closed' ? '已关闭' : '未开启');
</script>

<span class={`chip period-chip st-${status}`}><i class="dot"></i>{label}</span>

<style>
  .chip {
    display: inline-flex; align-items: center; gap: 6px;
    padding: 2px 8px; border-radius: 999px; font-size: 12px; white-space: nowrap;
  }
  .chip .dot { width: 7px; height: 7px; border-radius: 50%; background: currentColor; }

  .st-planned { background: var(--color-hover); color: var(--color-text-muted); }
  .st-active { background: var(--color-primary-soft); color: var(--color-primary); }
  .st-closed { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); }
</style>
