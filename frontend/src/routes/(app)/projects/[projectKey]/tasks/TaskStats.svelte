<script lang="ts">
  import type { TaskStats } from '$lib/features/task-stats';

  interface Props {
    stats: TaskStats;
  }

  let { stats }: Props = $props();
</script>

<!-- 四个视图页头共用同一条元数据,数字着色区分:进行中=主题色、已完成=绿、逾期=红。 -->
<span class="meta-item"><b class="num">{stats.total}</b> 项任务</span><span class="sep">·</span>
<span class="meta-item"><b class="num in-progress">{stats.inProgress}</b> 项进行中</span><span class="sep">·</span>
<span class="meta-item"><b class="num done">{stats.done}</b> 项已完成</span><span class="sep">·</span>
<span class="meta-item"><b class="num overdue">{stats.overdue}</b> 项逾期</span>

<style>
  .num { font-weight: 500; color: var(--color-text); margin-right: 2px; }
  .num.in-progress { color: var(--color-primary); }
  .num.done { color: var(--color-success); }
  .num.overdue { color: var(--color-danger); }
</style>
