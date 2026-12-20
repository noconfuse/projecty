import { apiGet, apiPost } from './client';
import type { TaskView } from './types';

const key = (value: string) => encodeURIComponent(value);

// —— 阶段任务链 ——
// 朴捷的设计里「阶段 = 任务」：链模板把一条需求线的标准阶段预置成可一键生成的任务组，
// 生成「前缀 · 阶段」任务 + 依赖边（DAG，前置完成自动解禁后续）+「链:前缀」标签。
// 链不是实体，只是生成器。线性的是交付物门槛，不是工作先后——deps 指向多个前置时
// 本阶段与兄弟阶段可并行（如「用例编写」依赖需求+方案，与「开发实现」并行）。
export type ChainStage = { suffix: string; task_type: string; goal: string; deps: number[] };
export type ChainTemplate = { key: string; name: string; stages: ChainStage[] };

export type InstantiateChainInput = {
  template: string;
  title_prefix: string;
  milestone_id?: string | null;
  period_ids?: string[];
  assignee_id?: string | null;
  reviewer_id?: string | null;
  client_request_id?: string;
};

export type InstantiateChainResult = { chain_label: string; tasks: TaskView[] };

export function listChainTemplates() {
  return apiGet<ChainTemplate[]>('/task-chains/templates');
}

export function instantiateTaskChain(projectKey: string, input: InstantiateChainInput) {
  return apiPost<InstantiateChainResult>(`/projects/${key(projectKey)}/task-chains/instantiate`, input);
}
