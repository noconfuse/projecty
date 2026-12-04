<script lang="ts" module>
  import type { ProjectDependencyEdge } from '$lib/api/types';

  /** hover 清单里的一项:阻塞/被阻塞对端任务。 */
  export type DepRefItem = { taskKey: string; title: string };

  export type DependencyRefs = { blockedBy: Map<string, DepRefItem[]>; blocks: Map<string, DepRefItem[]> };

  /**
   * 从项目级边表建每个任务的 hover 清单(计数本身由 TaskView 的 blocked_by_open_count/blocks_open_count 给出,这里只管清单)。
   * 口径与计数一致:前置已完成的边两个方向都不收(阻塞关系随前置完成而解除);在此之上 blocks(我卡谁)还要求被阻塞端也未完成。
   * 边表自带双端标题与完成状态(task_title/task_is_done/depends_on_title/is_done),调用方不需要再建任务索引 ——
   * 跨项目列表(「任务」页/工作台)没有低成本的全量任务索引,全靠边表自给。
   */
  export function buildDependencyRefs(edges: ProjectDependencyEdge[]): DependencyRefs {
    const push = (map: Map<string, DepRefItem[]>, key: string, item: DepRefItem) => {
      const list = map.get(key);
      if (list) list.push(item);
      else map.set(key, [item]);
    };
    const blockedBy = new Map<string, DepRefItem[]>();
    const blocks = new Map<string, DepRefItem[]>();
    for (const edge of edges) {
      if (edge.is_done) continue;
      push(blockedBy, edge.task_key, { taskKey: edge.depends_on_task_key, title: edge.depends_on_title });
      if (!edge.task_is_done) push(blocks, edge.depends_on_task_key, { taskKey: edge.task_key, title: edge.task_title });
    }
    return { blockedBy, blocks };
  }

  /** 清单最多列 5 条,超出折叠成「等 N 项」——原生 title 不设防会撑出几十行。 */
  function tip(label: string, items: DepRefItem[]) {
    if (!items.length) return label;
    const lines = items.slice(0, 5).map((item) => `${item.taskKey} ${item.title}`);
    if (items.length > 5) lines.push(`等 ${items.length} 项`);
    return `${label}\n${lines.join('\n')}`;
  }
</script>

<script lang="ts">
  interface Props {
    /** 未完成前置数(TaskView.blocked_by_open_count),>0 显示「被阻塞」徽标。 */
    blockedByCount?: number;
    /** 被本任务阻塞且未完成的后续数(TaskView.blocks_open_count),>0 显示「阻塞别人」徽标。 */
    blocksCount?: number;
    blockedByList?: DepRefItem[];
    blocksList?: DepRefItem[];
  }

  let { blockedByCount = 0, blocksCount = 0, blockedByList = [], blocksList = [] }: Props = $props();
</script>

{#if blockedByCount > 0}
  <span class="dep-badge blocked-by" title={tip(`被 ${blockedByCount} 项未完成前置阻塞,先推进前置:`, blockedByList)}>
    <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="8" r="5.8" /><path d="M4.1 4.1l7.8 7.8" /></svg>
    {blockedByCount}
  </span>
{/if}
{#if blocksCount > 0}
  <span class="dep-badge blocks" title={tip(`阻塞着 ${blocksCount} 项未完成任务:`, blocksList)}>
    <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6.9 9.1a2.8 2.8 0 0 0 4 0l1.9-1.9a2.83 2.83 0 0 0-4-4l-1 1" /><path d="M9.1 6.9a2.8 2.8 0 0 0-4 0l-1.9 1.9a2.83 2.83 0 0 0 4 4l1-1" /></svg>
    {blocksCount}
  </span>
{/if}

<style>
  /* 与 .subtask-progress/.lm-pill 同一胶囊体系;配色纪律:被阻塞用 danger(警示语义),
     阻塞别人用中性色(对齐 .subtask-progress),不引入新色相。 */
  .dep-badge { display: inline-flex; align-items: center; gap: 3px; flex: none; padding: 1px 7px; border-radius: 999px; font-family: var(--font-mono); font-size: 11px; line-height: 1.6; }
  .dep-badge svg { width: 10px; height: 10px; flex: none; }
  .dep-badge.blocked-by { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .dep-badge.blocks { background: var(--color-hover); color: var(--color-text-muted); }
</style>
