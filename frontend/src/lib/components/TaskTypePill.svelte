<script lang="ts">
  import { taskTypeLabel } from '$lib/features/task-types';

  let { taskType }: { taskType: string } = $props();
  const label = $derived(taskTypeLabel(taskType));
</script>

<span class={`chip type-chip type-${taskType}`}><i class="dot"></i>{label}</span>

<style>
  .chip {
    display: inline-flex; align-items: center; gap: 6px;
    padding: 2px 8px; border-radius: 999px; font-size: 12px; white-space: nowrap;
  }
  .chip .dot { width: 7px; height: 7px; border-radius: 50%; background: currentColor; }

  .type-feature { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .type-bug { background: color-mix(in srgb, var(--color-danger) 15%, transparent); color: var(--color-danger); }
  .type-design { background: color-mix(in srgb, var(--type-design) 15%, transparent); color: var(--type-design); }
  .type-revert { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .type-improvement, .type-refactor { background: color-mix(in srgb, var(--type-teal) 15%, transparent); color: var(--type-teal); }
  .type-docs, .type-chore { background: var(--color-hover); color: var(--color-text-muted); }
</style>
