import type { ProjectStatus, TaskView } from '$lib/api/types';

export interface TaskStats {
  total: number;
  inProgress: number;
  done: number;
  overdue: number;
}

const isOverdue = (task: TaskView) => Boolean(task.due_at && new Date(task.due_at) < new Date());

// 任务页四个视图的页头统计共用同一口径:基于全量(未过滤)任务按状态分类汇总,筛选不影响计数。
export function computeTaskStats(tasks: TaskView[], statuses: ProjectStatus[]): TaskStats {
  const byStatus = new Map<string, number>();
  for (const task of tasks) byStatus.set(task.status_id, (byStatus.get(task.status_id) ?? 0) + 1);
  let inProgress = 0;
  let done = 0;
  for (const status of statuses) {
    const count = byStatus.get(status.id) ?? 0;
    if (status.category === 'active') inProgress += count;
    if (status.category === 'done') done += count;
  }
  return { total: tasks.length, inProgress, done, overdue: tasks.filter(isOverdue).length };
}
