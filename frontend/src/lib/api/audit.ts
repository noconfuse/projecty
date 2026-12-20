import { apiDelete, apiDownload, apiGet, apiPost } from './client';
import type { AdminLogStats, AnomalyListResponse, AuditFacetsResponse, AuditIntegrity, AuditListResponse, RuleIgnore } from './types';
const key = (value: string) => encodeURIComponent(value);
// 与 listTasks 同一套约定:page / pageSize 位置参数 + 可选的筛选对象。
type LogFilters = {
  /** 精确匹配日志 id。告警通知（H 系列）深链定位单条日志用 */
  id?: string;
  /** 关键词:后端模糊匹配摘要 / 动作 / 模块 / 目标类型 */
  keyword?: string;
  /** 精确匹配模块,取值来自 listProjectLogFacets */
  module?: string;
  /** 精确匹配动作,取值来自 listProjectLogFacets */
  action?: string;
  /** 精确匹配目标类型,取值来自 listProjectLogFacets */
  targetType?: string;
  /** 请求来源: web / mcp / openapi / system */
  requestSource?: string;
  /** 仅 admin 接口: 限定项目 id */
  projectId?: string;
  /** 仅 admin 接口: 限定操作人 */
  actorUserId?: string;
  /** 精确匹配任务 id(三个日志接口都生效)。异常事件「查看关联日志」跳转用(docs/18 §4) */
  taskId?: string;
  /** 精确匹配 API Key id(三个日志接口都生效)。api_key 维度异常事件的关联日志定位用 */
  apiKeyId?: string;
  /** 精确匹配请求 id。用户报障给一个 `x-request-id` 时,拿它捞这次请求写下的全部审计记录 */
  requestId?: string;
  /** 时间窗下界(RFC3339/ISO 串, 如 new Date(...).toISOString());后端对 created_at >= since 过滤 */
  since?: string;
  /** 时间窗上界(默认到现在)。异常事件跳转带 window_end,只回看事件窗口内的日志 */
  until?: string;
};
function filterParams(filters: LogFilters) {
  const params = new URLSearchParams();
  if (filters.id) params.set('id', filters.id);
  if (filters.keyword?.trim()) params.set('q', filters.keyword.trim());
  if (filters.module) params.set('module', filters.module);
  if (filters.action) params.set('action', filters.action);
  if (filters.targetType) params.set('target_type', filters.targetType);
  if (filters.requestSource) params.set('request_source', filters.requestSource);
  if (filters.projectId) params.set('project_id', filters.projectId);
  if (filters.actorUserId) params.set('actor_user_id', filters.actorUserId);
  if (filters.taskId) params.set('task_id', filters.taskId);
  if (filters.apiKeyId) params.set('api_key_id', filters.apiKeyId);
  if (filters.requestId) params.set('request_id', filters.requestId);
  if (filters.since) params.set('since', filters.since);
  if (filters.until) params.set('until', filters.until);
  return params;
}
export function listProjectLogs(projectKey: string, page = 1, pageSize = 50, filters: LogFilters = {}) {
  const params = filterParams(filters);
  params.set('page', String(page));
  params.set('page_size', String(pageSize));
  return apiGet<AuditListResponse>(`/projects/${key(projectKey)}/logs?${params}`);
}
/** 项目日志的可选筛选项(模块 / 动作 / 目标类型去重 + 计数),供筛选下拉使用。 */
export function listProjectLogFacets(projectKey: string) { return apiGet<AuditFacetsResponse>(`/projects/${key(projectKey)}/logs/facets`); }
export function listTaskLogs(taskKey: string, page = 1, pageSize = 50, filters: LogFilters = {}) {
  const params = filterParams(filters);
  params.set('page', String(page));
  params.set('page_size', String(pageSize));
  return apiGet<AuditListResponse>(`/tasks/${key(taskKey)}/logs?${params}`);
}
/** 全局操作日志(仅超级管理员),支持 request_source 筛选。 */
export function listAdminLogs(page = 1, pageSize = 50, filters: LogFilters = {}) {
  const params = filterParams(filters);
  params.set('page', String(page));
  params.set('page_size', String(pageSize));
  return apiGet<AuditListResponse>(`/admin/operation-logs?${params}`);
}
/** 管理端日志统计（含 risk_summary 真实风险聚合，docs/14 §5.4）；scope 由后端按登录人判定，无查询参数。 */
export function getAdminLogStats() { return apiGet<AdminLogStats>('/admin/operation-logs/stats'); }
/** 时序异常事件聚合（A1/A2/A3/A4/A5/A7/A8/A9/A11/A12，docs/14 §3、docs/16 §3）。window 形如 30m/24h/7d，默认 24h。 */
export function listAdminLogAnomalies(filters: { projectId?: string; window?: string } = {}) {
  const params = new URLSearchParams();
  if (filters.projectId) params.set('project_id', filters.projectId);
  if (filters.window) params.set('window', filters.window);
  const qs = params.toString();
  return apiGet<AnomalyListResponse>(`/admin/operation-logs/anomalies${qs ? `?${qs}` : ''}`);
}
/** 审计完整性快照（docs/13）：hash 链状态 + Kill Switch 状态。仅 super admin 可访问。 */
export function getAuditIntegrity() { return apiGet<AuditIntegrity>('/admin/audit/integrity'); }
export function downloadProjectLogs(projectKey: string) { return apiDownload(`/projects/${key(projectKey)}/logs/export`); }
export function downloadAdminLogs() { return apiDownload('/admin/operation-logs/export'); }
/** 人工纠偏（撤回 agent 操作）。note 为可选的撤回原因，写入原日志 review_note。 */
export function revertLog(logId: string, note?: string) {
  return apiPost<unknown>(`/operation-logs/${key(logId)}/revert`, { note: note?.trim() || undefined });
}
/** 已忽略的风险/异常规则列表。超管全量；项目经理只看全局 + 自管项目。 */
export function listRuleIgnores() { return apiGet<RuleIgnore[]>('/admin/rule-ignores'); }
/** 忽略一条规则（rule 如 A5/H14）。project_id 不传 = 全局忽略（仅超管）；项目经理只能忽略自管项目。 */
export function createRuleIgnore(input: { rule: string; project_id?: string; reason?: string }) {
  return apiPost<RuleIgnore>('/admin/rule-ignores', input);
}
/** 取消忽略。 */
export function deleteRuleIgnore(ignoreId: string) {
  return apiDelete<{ deleted: boolean }>(`/admin/rule-ignores/${key(ignoreId)}`);
}

/** Agent 出站审计事件（docs/07 P2）：由员工机器上的助手上报，仅超管可查。 */
export interface AgentEgressEvent {
  id: string;
  user_id: string;
  run_id: string;
  actor: string;
  source: string;
  target: string;
  method: string;
  decision: 'allow' | 'deny';
  direction: 'read' | 'egress' | 'inspect';
  risk: 'info' | 'warn' | 'high';
  rule: string;
  skill: string | null;
  occurred_at: string;
  created_at: string;
}

/** 按风险 / 员工 / run 过滤；不传 = 全量最近 100 条。 */
export function listAgentEgress(filters: { risk?: string; userId?: string; runId?: string; limit?: number } = {}) {
  const params = new URLSearchParams();
  if (filters.risk) params.set('risk', filters.risk);
  if (filters.userId) params.set('user_id', filters.userId);
  if (filters.runId) params.set('run_id', filters.runId);
  if (filters.limit) params.set('limit', String(filters.limit));
  const qs = params.toString();
  return apiGet<AgentEgressEvent[]>(`/agent-egress/events${qs ? `?${qs}` : ''}`);
}

/** Agent 执行链路摘要（docs/07 P2）：网站端 E 系列规则跑完的结果在 risk/flags。 */
export interface AgentRunTrace {
  id: string;
  user_id: string;
  run_id: string;
  actor: string;
  connection: string;
  trigger: string;
  client: string;
  verdict: string;
  risk: 'info' | 'warn' | 'high' | 'critical';
  flags: string;
  step_count: number;
  trace: unknown | null;
  started_at: string;
  ended_at: string | null;
  created_at: string;
}

export function listAgentRunTraces(filters: { risk?: string; limit?: number } = {}) {
  const params = new URLSearchParams();
  if (filters.risk) params.set('risk', filters.risk);
  if (filters.limit) params.set('limit', String(filters.limit));
  const qs = params.toString();
  return apiGet<AgentRunTrace[]>(`/agent-run-traces${qs ? `?${qs}` : ''}`);
}

export function getAgentRunTrace(runId: string) {
  return apiGet<AgentRunTrace | null>(`/agent-run-traces/${encodeURIComponent(runId)}`);
}

/** Agent 级风险汇总（按凭证属主聚合，规则映射不评分）。 */
export interface AgentRiskRow {
  user_id: string;
  display_name: string;
  level: 'critical' | 'high' | 'warn' | 'info';
  e1: number;
  e2: number;
  e3: number;
  e4: number;
  denied: number;
  trace_count: number;
  last_seen: string | null;
}

export function listAgentRisk(days = 7) {
  return apiGet<AgentRiskRow[]>(`/agent-egress/agents/risk?days=${days}`);
}

/** 处置台：按 (Key, Agent 类型) 聚合的风险行。 */
export interface KeyRiskEvidence {
  run_id: string;
  flags: string;
  risk: string;
  started_at: string;
  verdict: string;
}
export interface KeyRiskRow {
  key_id: string | null;
  key_name: string;
  key_prefix: string;
  key_revoked: boolean;
  user_id: string;
  owner_name: string;
  client: string;
  trigger: string;
  connection: string;
  level: 'critical' | 'high' | 'warn' | 'info';
  e1: number;
  e2: number;
  e3: number;
  e4: number;
  denied: number;
  trace_count: number;
  last_seen: string | null;
  reasons: string[];
  evidence: KeyRiskEvidence[];
}

export function listKeyRisks(days = 7) {
  return apiGet<KeyRiskRow[]>(`/agent-egress/key-risks?days=${days}`);
}
