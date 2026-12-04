export type SystemRole = 'super_admin' | 'user';
export type ProjectRole = 'manager' | 'member' | 'viewer';
export type Priority = 'urgent' | 'high' | 'medium' | 'low' | 'none';
export type TaskType = 'feature' | 'bug' | 'design' | 'revert' | 'improvement' | 'refactor' | 'docs' | 'chore';
/** 关闭结论（与状态正交）：fixed=已修复 deferred=暂缓 wontfix=不予修复 duplicate=重复 unreproducible=无法复现。仅 bug 位于完成列时非空。 */
export type Resolution = 'fixed' | 'deferred' | 'wontfix' | 'duplicate' | 'unreproducible';
export type MeResponse = { id: string; account: string; display_name: string; email: string | null; system_role: SystemRole; must_change_password: boolean; onboarded_at: string | null; onboarding_state: Record<string, unknown>; demo_mode?: boolean };
export type ProjectView = { id: string; project_key: string; name: string; description: string | null; primary_department_id: string | null; archived_at: string | null; deleted_at: string | null; delete_reason: string | null; created_at: string; updated_at: string; task_number_seed: number; current_period: PeriodBrief | null; repo_url: string | null };
export type ProjectListResponse = { items: ProjectView[]; page: number; page_size: number; has_more: boolean; total: number };
export type ProjectStatus = { id: string; project_id: string; name: string; category: string; sort_order: number; is_default: boolean; created_at: string; updated_at: string };
export type LabelView = { id: string; name: string };
export type TaskView = { id: string; task_key: string; project_id: string; parent_task_id: string | null; task_number: number; title: string; description: string | null; priority: Priority; task_type: TaskType; status_id: string; position: number; assignee_id: string | null; assignee_name: string | null; reviewer_id: string | null; reviewer_name: string | null; reporter_id: string; start_at: string | null; due_at: string | null; milestone_id: string | null; milestone_name: string | null; estimated_hours: string | null; resolution: Resolution | null; labels: LabelView[]; periods: PeriodLite[]; subtask_total: number; subtask_done: number; blocked_by_open_count: number; blocks_open_count: number; created_at: string; updated_at: string };
export type TaskListResponse = { items: TaskView[]; page: number; page_size: number; has_more: boolean; total: number };
export type TaskListItem = TaskView & { project_key: string; project_name: string; status_name: string; status_category: string };
export type CrossProjectTaskListResponse = { items: TaskListItem[]; page: number; page_size: number; has_more: boolean; total: number };
export type TaskRefView = { dependency_id: string; task_id: string; task_key: string; title: string; status_name: string; status_category: string; is_done: boolean };
export type TaskDependencies = { blocked_by: TaskRefView[]; blocks: TaskRefView[] };
export type ProjectDependencyEdge = { dependency_id: string; task_key: string; task_title: string; task_is_done: boolean; depends_on_task_key: string; depends_on_title: string; is_done: boolean };
export type ProjectDependencyListResponse = { items: ProjectDependencyEdge[] };
export type DeletedTaskItem = { id: string; task_key: string; title: string; status_name: string; project_key: string; project_name: string; deleted_at: string | null; deleted_by_name: string | null; delete_reason: string | null };
export type DeletedTaskListResponse = { items: DeletedTaskItem[]; page: number; page_size: number; has_more: boolean; total: number };
/** 彻底删除(purge)的清单:dry-run 与真删返回同一结构,dry_run 区分。 */
export type PurgeTableCount = { table: string; count: number; cascade: boolean };
export type PurgeManifest = { project_id: string; project_key: string; project_name: string; dry_run: boolean; tables: PurgeTableCount[]; total_rows: number };
/** 任务 purge 清单:父任务会连带其已逻辑删除的子任务,subtask_count 是连带数。 */
export type TaskPurgeManifest = { task_id: string; task_key: string; task_title: string; project_key: string; dry_run: boolean; subtask_count: number; tables: PurgeTableCount[]; total_rows: number };
export type DepartmentView = { id: string; parent_id: string | null; name: string; code: string; sort_order: number; created_at: string; updated_at: string; deleted_at: string | null; path_codes: string[]; path_names: string[] };
export type DepartmentListResponse = { items: DepartmentView[] };
export type DepartmentMember = { user_id: string; account: string; display_name: string; system_role: 'user' | 'super_admin'; is_active: boolean; joined_at: string };
export type DepartmentMemberListResponse = { department_id: string; items: DepartmentMember[] };
/** 组织架构**全量**视图里的成员：`DepartmentMember` + 它属于哪个部门。 */
export type OrgTreeMember = DepartmentMember & { department_id: string };
/**
 * `GET /departments/org-tree` 的响应。**任何登录用户**都能拿到全公司
 * （与 `/departments` 的「只看自己那棵树」刻意不同）。
 * `departments` 是**扁平**列表（带 `parent_id` / `path_names`），树由调用方自己拼。
 */
export type OrgTreeResponse = { departments: DepartmentView[]; members: OrgTreeMember[] };
export type ProjectMember = { user_id: string; account: string; display_name: string; role: ProjectRole; created_at: string; revoked_at: string | null; is_active: boolean; source: 'direct' | 'department'; department_id: string | null; department_name: string | null;
  /** 仅 direct 行可能非空：同一个人还有部门卡时，部门卡带出的最强角色。生效角色 = max(role, dept_role)。 */
  dept_role?: 'member' | 'viewer' | null;
  /** 提供 dept_role 的部门名。 */
  dept_department_name?: string | null };
export type ProjectMemberListResponse = { items: ProjectMember[] };
export type MemberCandidate = { user_id: string; account: string; display_name: string; in_project: boolean; via_department: boolean; departments: string[] };
export type MemberCandidatesResponse = { items: MemberCandidate[] };
export type ProjectRepo = { remote_url: string | null };
export type ProjectDepartmentGrant = { department_id: string; role: 'member' | 'viewer'; created_at: string; revoked_at: string | null };
export type ProjectDepartmentGrantListResponse = { items: ProjectDepartmentGrant[] };
export type Milestone = {
  id: string;
  project_id: string;
  name: string;
  due_date: string | null;
  owner_user_id: string | null;
  owner_name: string | null;
  is_reached: boolean;
  task_total: number;
  task_done: number;
  /** 0-100 */
  progress_percent: number;
  /** reached / on_track / at_risk / delayed / no_due_date */
  computed_status: string;
  created_at: string;
  updated_at: string;
  deleted_at: string | null;
};
export type MilestoneListResponse = { items: Milestone[]; page: number; page_size: number; has_more: boolean; total: number };
export type PeriodStatus = 'planned' | 'active' | 'closed';
export type PeriodLite = { id: string; name: string; status: PeriodStatus; start_date: string | null; deferred_at: string | null };
export type PeriodBrief = { id: string; name: string; status: PeriodStatus; start_date: string | null; end_date: string | null; task_total: number; task_done: number };
export type Period = { id: string; project_id: string; name: string; status: PeriodStatus; start_date: string | null; end_date: string | null; task_total: number; task_done: number; progress_percent: number; time_percent: number; health: 'closed' | 'on_track' | 'at_risk' | 'off_track' | 'none'; days_remaining: number | null; created_at: string; updated_at: string; deleted_at: string | null };
export type PeriodListResponse = { items: Period[]; page: number; page_size: number; has_more: boolean; total: number };
export type Attachment = { id: string; task_id: string; comment_id: string | null; file_name: string; object_key: string; mime_type: string; byte_size: number; uploader_id: string; uploader_name: string; url: string; created_at: string };
export type UploadSession = { upload_id: string; status: string; chunk_size: number; total_bytes: number; total_chunks: number; received_chunks: number[] };
export type Comment = { id: string; task_id: string; author_id: string; author_name: string; body: string; created_at: string; updated_at: string; deleted_at: string | null; attachments: Attachment[] };
/** 评论分页响应：items 按时间倒序（最新在前）。 */
export type CommentListResponse = { items: Comment[]; page: number; page_size: number; has_more: boolean; total: number };
export type ReviewStatus = 'none' | 'flagged' | 'acknowledged' | 'corrected' | 'disputed';
// —— 风险检测（docs/14）：等级与静态规则命中标记，由后端 enrich 管道附带 ——
export type RiskLevel = 'low' | 'medium' | 'high' | 'critical';
export type RiskFlag = { rule: string; level: RiskLevel; reason: string };
export type OperationLog = {
  id: string; actor_user_id: string; module: string; action: string;
  project_id: string | null; task_id: string | null;
  target_type: string; target_id: string | null; summary: string;
  diff: unknown; snapshot: unknown; request_source: string; api_key_id: string | null;
  input_snapshot: unknown | null; output_snapshot: unknown | null;
  result: string; // success / blocked（docs/16 §2：被规则拦截的失败尝试留痕）
  agent_info: { name?: string; version?: string; model?: string; [key: string]: unknown } | null;
  created_at: string;
  review_status?: ReviewStatus;
  review_note?: string | null;
  reviewed_by?: string | null;
  reviewed_by_name?: string | null;
  reviewed_at?: string | null;
  /** 产生这条日志的 HTTP 请求 id（历史数据为 null），与响应头 `x-request-id` 同值 */
  request_id: string | null;
  // —— Humanize 字段（后端返回，不存在时为 null） ——
  actor_name: string | null;
  project_name: string | null;
  project_key: string | null;
  task_key: string | null;
  task_title: string | null;
  from_status_name: string | null;
  to_status_name: string | null;
  assignee_name: string | null;
  human_summary: string | null;
  // 可读变更明细（后端读取时 resolve：字段中文名 + ID 已换成名称）；空数组 = 无 diff 或全是嵌套对象
  diff_display: { label: string; value: string }[];
  // 后端静态风险规则（H 系列）命中结果；空数组 = 未命中
  risk_flags: RiskFlag[];
};
export type AuditListResponse = { items: OperationLog[]; page: number; page_size: number; total: number; has_more: boolean };
// —— 时序异常事件（A 系列，docs/14 §3）：聚合事件而非逐条日志 ——
export type AnomalyEvent = {
  rule: string; level: RiskLevel; summary: string;
  project_id: string | null; task_id: string | null; task_key: string | null;
  api_key_id: string | null; key_prefix: string | null;
  target_id: string | null; wiki_title: string | null;
  window_start: string; window_end: string; event_count: number; sample_log_ids: string[];
};
export type AnomalyListResponse = { items: AnomalyEvent[]; since: string; until: string };
// —— 已忽略的风险/异常规则（/admin/rule-ignores，「忽略该规则」功能） ——
export type RuleIgnore = {
  id: string;
  rule: string;
  project_id: string | null;
  project_name: string | null;
  global: boolean;
  reason: string | null;
  created_by: string;
  created_by_name: string;
  created_at: string;
};
// —— 审计完整性快照（/admin/audit/integrity，docs/13） ——
export type AuditHashReport = { total_rows: number; backfilled: number; tampered: number; chain_broken: number; last_checked_at?: string | null };
export type AuditIntegrity = { integrity_level: 'pending' | 'ok' | 'warn' | 'broken'; kill_switch_active: boolean; hash: AuditHashReport | null };
// —— 管理端日志统计（/admin/operation-logs/stats） ——
export type AdminLogStats = {
  today_total: number;
  today_mcp: number;
  top_modules: { module: string; count: number }[];
  active_api_keys: { api_key_id: string | null; key_prefix: string | null; call_count: number; module_distribution: Record<string, number>; last_call_at: string | null }[];
  anomaly_flags: { high_mcp_ratio: boolean; mcp_ratio: number; no_api_key_activity: boolean };
  risk_summary: { high_count: number; critical_count: number; top_projects: { project_id: string | null; project_name: string; high_count: number; critical_count: number }[] };
  flagged_count: number;
};
export type AuditFacet = { value: string; count: number };
export type AuditFacetsResponse = { modules: AuditFacet[]; actions: AuditFacet[]; target_types: AuditFacet[] };
export type SearchResult = { projects: (ProjectView & { snippet: string | null })[]; tasks: (TaskView & { snippet: string | null })[]; users: { id: string; account: string; display_name: string }[]; departments: { id: string; code: string; name: string; parent_id: string | null }[] };
export type UserView = { id: string; account: string; display_name: string; system_role: SystemRole; is_active: boolean; last_login_at: string | null; created_at: string; departments: { id: string; name: string }[] };
export type UserListResponse = { items: UserView[]; page: number; page_size: number; has_more: boolean; total: number };
/**
 * 「可提及的人」（`GET /users/mentionable`）：文档正文 `@人` 的候选池。
 * ⚠️ **只有 id + 姓名**，后端故意最小暴露（这个接口任何登录用户都能调，不该变成通讯录）。
 *    所以别拿 `UserView` 复用。
 */
export type MentionableUser = { id: string; display_name: string };
export type MentionableListResponse = { items: MentionableUser[] };
export type UserImportRowResult = { row_number: number; account: string; success: boolean; message: string };
export type UserImportReport = { total: number; succeeded: number; failed: number; rows: UserImportRowResult[] };
export type Notification = { id: string; type: 'assigned' | 'review_requested' | 'commented' | 'status_changed' | 'risk_alert' | 'doc_changed' | 'unblocked' | 'updated' | 'deferred' | 'restored' | 'deleted' | 'project_added' | 'period_started' | 'period_closed' | 'milestone_reached' | 'milestone_due' | 'change_approval_requested' | 'change_approved' | 'change_rejected' | string; summary: string; task_key: string | null; project_key: string | null; /** 文档变更通知的深链目标（docs/15 §7）；任务类通知为 null */ wiki_id: string | null; /** H 系列风险告警（risk_alert）的深链目标日志 id：点击后落审计列表并打开该日志详情；A 系列聚合告警为 null */ log_id: string | null; /** 风险告警等级快照（low/medium/high/critical）；仅 risk_alert 有值 */ risk_level: string | null; read_at: string | null; created_at: string };
export type NotificationListResponse = { items: Notification[]; page: number; page_size: number; total: number; unread_count: number };
export type ApiKeyView = { id: string; name: string; key_prefix: string; can_reveal: boolean; /** L2 高危变更审批开关：开启后该 Key 改任务负责人/截止时间/预估工时会挂起待审批（无人值守场景用） */ require_approval_for_high_risk: boolean; last_used_at: string | null; expires_at: string | null; revoked_at: string | null; created_at: string };
export type AgentSkill = { name: string; description: string; content: string };
export type CreatedApiKey = { id: string; name: string; key_prefix: string; key: string; require_approval_for_high_risk: boolean; expires_at: string | null };

// —— L2 高危变更审批单 ——
export type DiffDisplayItem = { label: string; value: string };
// cancelled = 所属项目/任务被删除，单子作废（2026-10-25）
export type PendingChangeStatus = 'pending' | 'approved' | 'rejected' | 'expired' | 'superseded' | 'cancelled';
export type PendingChangeView = {
  id: string;
  task_id: string;
  task_key: string;
  task_title: string;
  project_id: string;
  project_key: string;
  requester_id: string;
  requester_name: string;
  risk_fields: string[];
  /** 本单实际改动的字段 key；批准按这些字段逐项判冲突 */
  fields: string[];
  /** 挂单后同一字段又被改过（中文标签）；非空 ⇒ 批准必然 409 */
  conflict_fields: string[];
  /** 迁移前老单没有字段基线，任务整行被改过 ⇒ 旧快照作废 */
  stale_snapshot: boolean;
  items: DiffDisplayItem[];
  status: PendingChangeStatus;
  resolution_note: string | null;
  resolver_name: string | null;
  resolved_at: string | null;
  expires_at: string;
  created_at: string;
};

export type WorkLogView = {
  id: string;
  project_id: string;
  project_key: string | null;
  task_id: string | null;
  task_key: string | null;
  user_id: string;
  user_name: string;
  work_date: string;
  hours: string;
  description: string | null;
  created_at: string;
  updated_at: string;
};

/** 工时分页响应：items 按日期倒序（最新在前）；total_hours 是筛选条件下全部工时合计（不随分页截断）。 */
export type WorkLogListResponse = { items: WorkLogView[]; page: number; page_size: number; has_more: boolean; total: number; total_hours: string | null };

export type ImportRowResult = { line: number; task_key: string; action: 'create' | 'skip'; ok: boolean; error: string | null };
export type ImportResult = {
  dry_run: boolean;
  total: number;
  created: number;
  skipped: number;
  rows: ImportRowResult[];
};

// —— 项目模板 ——
export type TemplateStatus = { name: string; category: string; sort_order: number; is_default: boolean };
export type TemplateCustomField = { field_key: string; field_name: string; field_type: string; options: unknown | null; default_value: unknown | null; is_required: boolean; sort_order: number };
export type TemplateTransitionRule = { from_category: string | null; to_category: string | null; project_role: string | null; task_relation: string | null; action: string; priority: number; task_types: string[] | null };
// 链仅声明「该行业推荐什么链」，apply 不自动实例化（链的语义单位是一条需求线，
// 建项目时没有可谈）——前缀由用户在推荐入口或任务页「阶段链」按需填。
export type TemplateChain = { template_key: string };
export type TemplateDoc = { title: string; content: string };
export type TemplateConfig = {
  statuses: TemplateStatus[]; labels: string[]; custom_fields: TemplateCustomField[];
  // 骨架四件（后端 #[serde(default)]，旧模板行可能缺席 ⇒ 前端一律 ?? [] 兜底）
  transition_rules?: TemplateTransitionRule[]; chains?: TemplateChain[]; initial_docs?: TemplateDoc[]; milestones?: string[];
};
export type TemplateView = { id: string; name: string; description: string | null; is_builtin: boolean; owner_user_id: string | null; config: TemplateConfig; created_at: string; updated_at: string };

// —— 自定义字段 ——
export type CustomFieldType = 'text' | 'number' | 'single_select' | 'multi_select';
export type FieldDefinitionView = { id: string; project_id: string; field_key: string; field_name: string; field_type: CustomFieldType; options: unknown | null; default_value: unknown | null; is_required: boolean; sort_order: number; created_at: string; updated_at: string };
export type TaskFieldValueView = { field_key: string; field_name: string; field_type: CustomFieldType; value: unknown };

// —— 统计 ——
export type Overview = { project_count: number; my_task_total: number; my_task_pending: number; my_task_overdue: number; my_task_due_soon: number; week_hours: string; week_start: string; week_end: string };
export type ProjectSummary = { project_id: string; project_key: string; project_name: string; task_total: number; task_by_status_category: Record<string, number>; done_count: number; overdue_count: number; completion_rate: string; estimated_hours_sum: string | null; actual_hours_sum: string; member_count: number };

/** 项目效能：周期漏斗 + 成员负载 + 交付趋势（管理者视角统计） */
export type ProjectEfficiency = {
  stage_cycle: { category: string; avg_days: number; count: number }[];
  member_load: { user_id: string; name: string; in_progress: number; open: number; overdue: number }[];
  delivery_trend: { week_start: string; created: number; done: number }[];
  quality: ProjectQuality;
};

/**
 * 交付质量卡：评审把关与重开率是全任务通用指标（任何行业都有返工）；
 * 缺陷趋势/按交付单元/发现阶段是「缺陷视角」，依赖「缺陷挂父任务」的挂载习惯——by_parent 宽口径、by_stage 严口径（父任务须在链里）。
 */
export type ProjectQuality = {
  bug_total: number;
  bug_done: number;
  bug_trend: { week_start: string; opened: number; closed: number }[];
  /** 缺陷平均关闭周期（天）；null = 无样本 */
  avg_fix_days: number | null;
  fix_sample: number;
  resolution_dist: { resolution: string; count: number }[];
  /** 交接单首轮通过率（%）；null = 无已评审首轮 */
  first_pass_rate: number | null;
  handover_reviewed: number;
  /** 重开率（%，全任务口径）；null = 无任务进过完成列 */
  reopen_rate: number | null;
  ever_done: number;
  /** 无父任务缺陷数（元指标：挂载范式使用率） */
  bug_orphan: number;
  by_parent: { parent_id: string; parent_key: string; parent_title: string; total: number; open: number }[];
  by_stage: { stage: string; count: number }[];
};

/** 工作台跨项目效能总览：项目排行 + 跨项目成员负载 + 全局交付趋势 */
export type OverviewEfficiency = {
  project_ranks: { project_id: string; project_key: string; project_name: string; task_total: number; done_count: number; completion_rate: number; overdue: number; week_done: number }[];
  member_load: { user_id: string; name: string; in_progress: number; open: number; overdue: number }[];
  delivery_trend: { week_start: string; created: number; done: number }[];
};

export type PeriodSummary = { period_id: string; period_name: string; period_status: string; start_date: string | null; end_date: string | null; project_id: string; project_key: string; project_name: string; task_total: number; task_by_status_category: Record<string, number>; done_count: number; overdue_count: number; completion_rate: string; estimated_hours_sum: string | null; actual_hours_sum: string };

// —— Webhook ——
export type WebhookSubscription = { id: string; channel_type: string; project_ids: string[]; url: string; secret_masked: boolean; events: string[]; is_active: boolean; created_at: string; updated_at: string };

// —— 状态流转规则 ——
export type TransitionCategory = 'todo' | 'active' | 'review' | 'done';
// require_approval 是已下线的历史占位动作（审批流从未实现），后端存量规则按 block 处理；
// 联合类型保留它仅为高级模式规则表能渲染存量数据，新建/编辑入口已移除。
// require_handover 是「进出评审中需交接单」的存在性开关规则，不参与 allow/block 优先级竞争。
export type TransitionAction = 'allow' | 'block' | 'require_approval' | 'require_handover';
export type TransitionRuleView = {
  id: string;
  project_id: string;
  from_category: TransitionCategory | null;
  to_category: TransitionCategory | null;
  project_role: ProjectRole | null;
  task_relation: 'assignee' | 'reviewer' | 'reporter' | null;
  action: TransitionAction;
  priority: number;
};

// —— 任务交接单（主任务交付-评审，一轮一张；单据是一篇项目文档）——
export type HandoverView = {
  id: string;
  /** 第几轮，从 1 递增 */
  round_no: number;
  wiki_id: string;
  /** 单据文档标题；文档已被删则为空串（前端据此提示） */
  wiki_title: string;
  created_by: string;
  created_at: string;
  /** null = 本轮还没评审；approved = 去了完成列；rejected = 退回 */
  outcome: 'approved' | 'rejected' | null;
  reviewed_at: string | null;
  /** 两个半边填没填 —— 服务端算（要解 CRDT），前端别自己解析正文 */
  delivery_filled: boolean;
  review_filled: boolean;
};
