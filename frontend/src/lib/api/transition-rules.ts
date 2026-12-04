import { apiGet, apiPut } from './client';
import type { TransitionRuleView } from './types';

const key = (value: string) => encodeURIComponent(value);

// 规则列表为只读：规则的写入口只有矩阵策略（GettingStarted 用它判断项目是否已配置流转规则）
export function listProjectRules(projectId: string) {
  return apiGet<TransitionRuleView[]>(`/projects/${key(projectId)}/transition-rules`);
}

// —— 矩阵策略 ——
export type MatrixPolicy = {
  role_to_categories: Record<string, string[]>;    // { manager: ["*"], member: ["todo","active"], ... }
  relation_to_categories: Record<string, string[]>; // { assignee: ["todo","active","review"], ... }
  require_handover_on_review: boolean;              // 进出「评审中」是否需要交接单（一个开关统管进/出）
  /** 交接单门槛适用的任务类型（null/缺省 = 全部类型） */
  handover_task_types?: string[] | null;
  allow_incomplete_subtasks: boolean;               // 允许子任务未完成时进「评审中」（默认关=门槛开启）
};

export function getProjectMatrixPolicy(projectId: string) {
  return apiGet<MatrixPolicy>(`/projects/${key(projectId)}/transition-rules/matrix`);
}
export function applyProjectMatrixPolicy(projectId: string, data: MatrixPolicy) {
  return apiPut<void>(`/projects/${key(projectId)}/transition-rules/matrix`, data);
}
