// 审计「操作 / 模块 / 目标」文案的统一收口 —— **这里只配图标**。
//
// 文案（action / module / target_type 的中文）在 `$lib/auditActions`，**全站唯一一份**：
// agentd 桌面端的「动态」面板用的是同一个文件的符号链接（`agentd/ui-app/src/lib/auditActions.ts`）。
// 后端每加一种 action，在 `$lib/auditActions` 里补一条，两端的界面自动跟上；图标只影响
// 这个页面，缺了会退回 'doc'，不会挡出英文。
//
// 历史：此前 humanizeAction 在 audit 列表、项目日志、AgentTraces 各抄了一份，详情弹窗还有
// 第四处内联三元 —— 后端每加一种 action，四处一起漏成英文。现在映射与文案各只有一处。

import type { IconName } from '$lib/components/icons/Icon.svelte';
import type { OperationLog } from '$lib/api/types';
import {
  COMMON_ACTION_TEXT,
  SPECIFIC_ACTION_TEXT,
  moduleText,
  targetTypeText
} from '$lib/auditActions';

export type ActionLabel = {
  icon: IconName;
  text: string;
  transition?: boolean;
  from?: string | null;
  to?: string | null;
};

// 与 module 无关的通用动作用哪枚图标。
const COMMON_ICONS: Record<string, IconName> = {
  create: 'plus',
  update: 'pencil',
  delete: 'trash',
  purge: 'trash',
  assign: 'users',
  revert: 'undo',
  restore: 'undo',
  logical_delete: 'trash',
  export: 'download'
};

// module:action 专用动作的图标。文案见 `$lib/auditActions::SPECIFIC_ACTION_TEXT`。
const SPECIFIC_ICONS: Record<string, IconName> = {
  'task:status_transition': 'swap',
  'task:move': 'move',
  'task:label_added': 'tag',
  'task:label_removed': 'tag',
  'task:dependency_added': 'branch',
  'task:dependency_removed': 'branch',
  'task:defer': 'pause',
  'task:copy': 'copy',
  'task:transition': 'swap',
  'task:task_imported_created': 'download',
  'task:task_imported_update': 'download',
  'task:override_assignee': 'alert',
  'task:override_status': 'alert',
  'task:update_pending_approval': 'info',
  'task:pending_change_approved': 'info',
  'task:pending_change_rejected': 'info',
  'task:work_log_created': 'clock',
  'project:archive': 'archive',
  'project:member_add': 'users',
  'project:member_update': 'users',
  'project:member_revoke': 'users',
  'project:department_grant': 'departments',
  'project:department_revoke': 'departments',
  'milestone:status_created': 'plus',
  'milestone:status_updated': 'pencil',
  'milestone:status_deleted': 'trash',
  'milestone:status_reordered': 'swap',
  'milestone:milestone_created': 'flag',
  'milestone:milestone_updated': 'pencil',
  'milestone:milestone_deleted': 'trash',
  'period:period_created': 'plus',
  'period:period_updated': 'pencil',
  'period:period_started': 'play',
  'period:period_closed': 'stop',
  'period:period_deferred': 'pause',
  'period:period_deleted': 'trash',
  'users:self_update': 'pencil',
  'users:notification_settings_updated': 'bell',
  'auth:api_key_created': 'key',
  'auth:api_key_revoked': 'key',
  'auth:api_key_deleted': 'key',
  'auth:api_key_require_approval_changed': 'key',
  'attachment:upload': 'attach',
  'attachment:delete': 'trash',
  'comment:comment_created': 'comment',
  'comment:comment_deleted': 'comment',
  'work_log:work_log_created': 'clock',
  'work_log:work_log_updated': 'clock',
  'work_log:work_log_deleted': 'clock',
  'webhook:webhook_created': 'send',
  'webhook:webhook_updated': 'send',
  'webhook:webhook_deleted': 'send',
  'wiki:save': 'doc',
  'wiki:create': 'plus',
  'wiki:update': 'pencil',
  'wiki:delete': 'trash',
  'wiki:export': 'download',
  'wiki:grant_created': 'lock',
  'wiki:grant_updated': 'lock',
  'wiki:grant_revoked': 'lock',
  'wiki:link': 'link',
  'wiki:unlink': 'link',
  'wiki:version_bookmark': 'bookmark',
  'wiki:version_milestone': 'bookmark',
  'wiki:version_restore': 'undo',
  'custom_fields:field_created': 'plus',
  'custom_fields:field_updated': 'pencil',
  'custom_fields:field_deleted': 'trash',
  'custom_fields:values_upserted': 'pencil',
  'custom_fields:cascade_delete_values': 'trash',
  'transition_rules:rule_create': 'plus',
  'transition_rules:rule_update': 'pencil',
  'transition_rules:rule_delete': 'trash',
  'transition_rules:rule_matrix_apply': 'filter',
  'audit:project_logs_export': 'download',
  'audit:task_logs_export': 'download',
  'audit:admin_logs_export': 'download',
  'audit:rule_ignore_created': 'bell-off',
  'audit:rule_ignore_deleted': 'bell',
  'system:smtp_config_updated': 'send'
};

/// 文案表 + 图标表 → `ActionLabel` 表（文案缺了不会出英文：它压根不在文案表里就不会进这里）。
function labelMap(
  texts: Record<string, string>,
  icons: Record<string, IconName>
): Record<string, ActionLabel> {
  const out: Record<string, ActionLabel> = {};
  for (const [key, text] of Object.entries(texts)) out[key] = { icon: icons[key] ?? 'doc', text };
  return out;
}

const GENERIC_ACTIONS = labelMap(COMMON_ACTION_TEXT, COMMON_ICONS);
const ACTION_LABELS = labelMap(SPECIFIC_ACTION_TEXT, SPECIFIC_ICONS);

export const moduleLabel = moduleText;
export const targetTypeLabel = targetTypeText;

// —— 筛选下拉(facets)文案 ——
// facet 接口按 action 单列聚合、不带 module 上下文,专用映射只有在「全模块无歧义」时才能复用:
// 同一 action 在多个模块文案不同(目前只有 export:wiki 导出文档 vs 通用导出,被通用表优先截住)就不翻。
const ACTION_FACET_LABELS: Record<string, string> = (() => {
  const seen = new Map<string, string | null>(); // null = 跨模块文案冲突,不翻
  for (const [key, label] of Object.entries(ACTION_LABELS)) {
    const action = key.slice(key.indexOf(':') + 1);
    const prev = seen.get(action);
    if (prev === undefined) seen.set(action, label.text);
    else if (prev !== label.text) seen.set(action, null);
  }
  const out: Record<string, string> = {};
  for (const [action, text] of seen) if (text) out[action] = text;
  // status_transition 在 humanizeAction 里是特判(带 from/to),这里单补
  out.status_transition = '改状态';
  return out;
})();

/** facet 下拉的 action 选项文案:通用动作 → 无歧义专用动作 → 原文(见 ACTION_FACET_LABELS 注释) */
export const actionFacetLabel = (action: string) =>
  GENERIC_ACTIONS[action]?.text ?? ACTION_FACET_LABELS[action] ?? action;

// 「操作」列/标题行:线性图标 + 短动作词。
export function humanizeAction(log: OperationLog): ActionLabel {
  const a = log.action;
  if (a === 'status_transition') {
    return { icon: 'swap', text: '改状态', transition: true, from: log.from_status_name, to: log.to_status_name };
  }
  const specific = ACTION_LABELS[`${log.module}:${a}`];
  if (specific) return specific;
  const generic = GENERIC_ACTIONS[a];
  if (generic) return generic;
  return { icon: 'doc', text: `${moduleLabel(log.module)} · ${a}` };
}

// 「目标」灰字:优先任务 key + 标题,否则目标类型中文 + 短 id。
export function targetSummary(log: OperationLog): string {
  if (log.task_key) {
    return log.task_title ? `${log.task_key} · ${log.task_title}` : log.task_key;
  }
  if (log.target_id) {
    const short = log.target_id.length > 10 ? log.target_id.slice(0, 10) + '…' : log.target_id;
    return `${targetTypeLabel(log.target_type)}/${short}`;
  }
  return targetTypeLabel(log.target_type);
}

// 「结果/摘要」行:后端 enrich 管道已生成人话(human_summary),直接用;没有才退回原始 summary。
// 旧数据 human_summary 开头带「🤖 」/「👤 」emoji 前缀,展示层剥掉 —— 是谁操作的,列表/详情
// 各有独立列与徽章,摘要里不该再冒出一个 emoji。
export const humanizeSummary = (log: OperationLog): string => {
  const raw = log.human_summary ?? log.summary;
  return raw.replace(/^[🤖👤]\s*/, '');
};
