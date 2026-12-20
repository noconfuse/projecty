import type { ProjectDependencyEdge, TaskView } from '$lib/api/types';

// 阶段链拓扑:链不是实体(实例化后只剩任务 + 「链:」标签),这里从同链任务 + 全项目
// 依赖边算出分层 —— 深度 = 链内最长前驱链(需求0、方案1、两个并行研发同为2、测试3)。
// 并行分支同层;孤立任务(链内无边)按 task_number 依次接到末尾,保持「新建在尾部」的直觉。
// 有环时回头边按 0 计,不死循环。ChainSteps(线性条)和 ChainGraph(树图)共用本模块。
export type ChainNode = { task: TaskView; depth: number };
/** 链内依赖边:from(前驱) → to(后继),值为 task_key。 */
export type ChainLink = { from: string; to: string };

export function layerChainTasks(members: TaskView[], edges: ProjectDependencyEdge[]): { nodes: ChainNode[]; links: ChainLink[] } {
  const keys = new Set(members.map((t) => t.task_key));
  const preds = new Map<string, string[]>();
  const connected = new Set<string>();
  const links: ChainLink[] = [];
  for (const e of edges) {
    if (!keys.has(e.task_key) || !keys.has(e.depends_on_task_key)) continue;
    preds.set(e.task_key, [...(preds.get(e.task_key) ?? []), e.depends_on_task_key]);
    connected.add(e.task_key);
    connected.add(e.depends_on_task_key);
    links.push({ from: e.depends_on_task_key, to: e.task_key });
  }
  const depthCache = new Map<string, number>();
  const visiting = new Set<string>();
  const depthOf = (key: string): number => {
    const cached = depthCache.get(key);
    if (cached !== undefined) return cached;
    if (visiting.has(key)) return 0;
    visiting.add(key);
    const d = (preds.get(key) ?? []).reduce((acc, p) => Math.max(acc, depthOf(p) + 1), 0);
    visiting.delete(key);
    depthCache.set(key, d);
    return d;
  };
  let maxDepth = -1;
  const raw = members.map((task) => {
    const d = connected.has(task.task_key) ? depthOf(task.task_key) : null;
    if (d !== null) maxDepth = Math.max(maxDepth, d);
    return { task, d };
  });
  // 孤立任务从已连接部分的最大深度之后依次占尾列;全链无边时从 0 起,退化为创建顺序的横排。
  let tail = maxDepth + 1;
  const nodes = raw
    .sort((a, b) => a.task.task_number - b.task.task_number)
    .map(({ task, d }) => ({ task, depth: d ?? tail++ }));
  return { nodes, links };
}

/** 拓扑顺序:(深度, task_number) 排序后的成员列表,线性条和「第几环」序号都按它。 */
export function orderChainTasks(members: TaskView[], edges: ProjectDependencyEdge[]): TaskView[] {
  return layerChainTasks(members, edges)
    .nodes.sort((a, b) => a.depth - b.depth || a.task.task_number - b.task.task_number)
    .map((n) => n.task);
}

/** 「支付重构 · 需求」取「 · 」后缀做环名;用户改过标题没命中时回退全标题。 */
export function chainStageName(task: TaskView): string {
  return task.title.split(' · ')[1] ?? task.title;
}
