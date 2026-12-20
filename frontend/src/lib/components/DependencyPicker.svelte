<script lang="ts">
  // 依赖任务选择:虚框触发,点开后可搜索任务,选中即建立「阻塞我」关系。
  import Dropdown from '$lib/components/Dropdown.svelte';
  import type { TaskView } from '$lib/api/types';

  interface Props {
    tasks: TaskView[];
    busy?: boolean;
    onpick: (taskKey: string) => void;
    ariaLabel?: string;
  }

  let { tasks, busy = false, onpick, ariaLabel = '选择依赖任务' }: Props = $props();
</script>

<Dropdown
  value=""
  options={tasks.map((t) => ({ value: t.task_key, label: `${t.task_key} · ${t.title}` }))}
  placeholder="添加依赖"
  {ariaLabel}
  disabled={busy}
  ghost
  searchable
  noChevron
  onselect={onpick}
>
  {#snippet trigger({ option, open })}
    <svg class="picker-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
    <span class="picker-label">添加依赖</span>
  {/snippet}
</Dropdown>

<style>
  .picker-icon { width: 14px; height: 14px; flex: none; }
  .picker-label { font-size: 12.5px; color: var(--color-text-muted); }
</style>
