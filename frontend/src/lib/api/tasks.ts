import { apiDownload, apiGet, apiPatch, apiPost } from './client';
import type { Comment, CommentListResponse, CrossProjectTaskListResponse, DeletedTaskListResponse, ImportResult, LabelView, ProjectDependencyListResponse, TaskDependencies, TaskListResponse, TaskPurgeManifest, TaskView } from './types';
const key = (value: string) => encodeURIComponent(value);
export type TaskFilters = {
  statusId?: string;
  parentTaskId?: string;
  taskType?: string;
  keyword?: string;
  assigneeId?: string;
  unassigned?: boolean;
  priority?: string;
  milestoneId?: string;
  labelId?: string;
  periodId?: string;
  overdue?: boolean;
  dueSoon?: boolean;
  /** true=仅被阻塞(有未完成前置),false=仅可推进;不传=全部。 */
  blocked?: boolean;
};
function filterParams(filters: TaskFilters) {
  const params = new URLSearchParams();
  if (filters.statusId) params.set('status_id', filters.statusId);
  if (filters.parentTaskId) params.set('parent_task_id', filters.parentTaskId);
  if (filters.taskType) params.set('task_type', filters.taskType);
  if (filters.keyword) params.set('keyword', filters.keyword);
  if (filters.assigneeId) params.set('assignee_id', filters.assigneeId);
  if (filters.unassigned) params.set('unassigned', 'true');
  if (filters.priority) params.set('priority', filters.priority);
  if (filters.milestoneId) params.set('milestone_id', filters.milestoneId);
  if (filters.labelId) params.set('label_id', filters.labelId);
  if (filters.periodId) params.set('period_id', filters.periodId);
  if (filters.overdue) params.set('overdue', 'true');
  if (filters.dueSoon) params.set('due_soon', 'true');
  if (filters.blocked !== undefined) params.set('blocked', String(filters.blocked));
  return params;
}
export function listTasks(projectKey: string, page = 1, pageSize = 20, filters: TaskFilters = {}) {
  const params = filterParams(filters);
  params.set('page', String(page));
  params.set('page_size', String(pageSize));
  return apiGet<TaskListResponse>(`/projects/${key(projectKey)}/tasks?${params}`);
}

/**
 * 逐页翻到 `has_more` 为 false，把某个项目的任务**拉齐**（返回数组，不是某一页）。
 *
 * ⚠️ 不要再写 `listTasks(projectKey, 1, 100)` 冒充「全部任务」—— 那只是**第 1 页**：
 *   项目任务超过 100 个时它会**静默少给**，而调用方（时间线 / 日历 / 父任务下拉 /
 *   根任务筛选 / 工时页的任务选择器）全都把返回值当全量在用 ——
 *   结果是图画不全、下拉选项缺项、筛选漏项，而且**一声不吭**。
 *   `page_size` 的后端上限就是 100（`tasks/service.rs` 的 `normalized()` 里
 *   `clamp(1, 100)`），所以「一次给完」没有捷径，只能翻页。
 *
 * 要**分页展示**（列表页那种带上一页/下一页的）就别用这个 —— 用 `listTasks` 自己管 page，
 * 并读 `has_more` / `total`（见 `tasks/ListView.svelte`）。
 */
export async function listAllProjectTasks(projectKey: string, filters: TaskFilters = {}, pageSize = 100): Promise<TaskView[]> {
  const all: TaskView[] = [];
  // 兜底上限：只防后端 `has_more` 恒为 true 时无限翻页，**不是产品上限**，正常到不了。
  for (let page = 1; page <= 50; page += 1) {
    const response = await listTasks(projectKey, page, pageSize, filters);
    all.push(...response.data.items);
    if (!response.data.has_more) break;
  }
  return all;
}
export function getTask(taskKey: string) { return apiGet<TaskView>(`/tasks/${key(taskKey)}`); }
export function getSubtasks(taskKey: string) { return apiGet<TaskView[]>(`/tasks/${key(taskKey)}/subtasks`); }
export function createTask(projectKey: string, input: { title: string; description?: string; priority?: string; task_type?: string; status_id?: string; assignee_id?: string | null; reviewer_id?: string | null; start_at?: string | null; due_at?: string | null; milestone_id?: string | null; estimated_hours?: number | null; period_ids?: string[]; client_request_id?: string }) { return apiPost<TaskView>(`/projects/${key(projectKey)}/tasks`, input); }
export function createSubtask(taskKey: string, input: { title: string; description?: string; priority?: string; task_type?: string; status_id?: string; assignee_id?: string | null; reviewer_id?: string | null; start_at?: string | null; due_at?: string | null; milestone_id?: string | null; estimated_hours?: number | null; client_request_id?: string }) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/subtasks`, input); }
export function updateTask(taskKey: string, input: { title?: string; description?: string | null; priority?: string; task_type?: string; assignee_id?: string | null; reviewer_id?: string | null; start_at?: string | null; due_at?: string | null; parent_task_id?: string | null; milestone_id?: string | null; estimated_hours?: number | null; period_ids?: string[]; resolution?: string; expected_updated_at?: string }) { return apiPatch<TaskView>(`/tasks/${key(taskKey)}`, input); }
export type CompletionWorkLog = { actual_hours?: number; work_log_note?: string; resolution?: string };
export function transitionTask(taskKey: string, statusId: string, completion?: CompletionWorkLog, expectedUpdatedAt?: string) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/transition`, { status_id: statusId, ...completion, expected_updated_at: expectedUpdatedAt }); }
export function deferTask(taskKey: string) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/defer`, {}); }
export function moveTask(taskKey: string, statusId: string, position: number, completion?: CompletionWorkLog) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/move`, { status_id: statusId, position, ...completion }); }
export function deleteTask(taskKey: string, reason?: string) { return apiPost<{ message: string }>(`/tasks/${key(taskKey)}/delete`, reason ? { reason } : {}); }
export function listComments(taskKey: string, page = 1, pageSize = 30) { return apiGet<CommentListResponse>(`/tasks/${key(taskKey)}/comments?page=${page}&page_size=${pageSize}`); }
export function createComment(taskKey: string, body: string, attachmentIds: string[] = []) { return apiPost<Comment>(`/tasks/${key(taskKey)}/comments`, { body, attachment_ids: attachmentIds.length ? attachmentIds : undefined }); }
export function deleteComment(commentId: string, reason?: string) { return apiPost<{ message: string }>(`/comments/${key(commentId)}/delete`, reason ? { reason } : {}); }

export type MyTaskScope = 'assignee' | 'reporter' | 'reviewer' | 'all';
export function listMyTasks(scope: MyTaskScope, page = 1, pageSize = 30, options: { keyword?: string; overdue?: boolean; dueSoon?: boolean; blocked?: boolean } = {}) {
  const params = new URLSearchParams({ scope, page: String(page), page_size: String(pageSize) });
  if (options.keyword) params.set('keyword', options.keyword);
  if (options.overdue) params.set('overdue', 'true');
  if (options.dueSoon) params.set('due_soon', 'true');
  if (options.blocked !== undefined) params.set('blocked', String(options.blocked));
  return apiGet<CrossProjectTaskListResponse>(`/tasks?${params}`);
}

export function listLabels(projectKey: string) { return apiGet<LabelView[]>(`/projects/${key(projectKey)}/labels`); }
export function addTaskLabel(taskKey: string, name: string) { return apiPost<LabelView>(`/tasks/${key(taskKey)}/labels`, { name }); }
export function removeTaskLabel(taskKey: string, labelId: string) { return apiPost<{ message: string }>(`/tasks/${key(taskKey)}/labels/${key(labelId)}/delete`, {}); }

export function listDependencies(taskKey: string) { return apiGet<TaskDependencies>(`/tasks/${key(taskKey)}/dependencies`); }
export function addDependency(taskKey: string, dependsOnTaskKey: string) { return apiPost<TaskDependencies>(`/tasks/${key(taskKey)}/dependencies`, { depends_on_task_key: dependsOnTaskKey }); }
export function removeDependency(taskKey: string, dependencyId: string, reason?: string) { return apiPost<TaskDependencies>(`/tasks/${key(taskKey)}/dependencies/${key(dependencyId)}/delete`, reason ? { reason } : {}); }
export function listProjectDependencies(projectKey: string) { return apiGet<ProjectDependencyListResponse>(`/projects/${key(projectKey)}/task-dependencies`); }

export function restoreTask(taskKey: string) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/restore`, {}); }
/** 彻底删除(仅超管)。默认 dry_run=true 只演习返回清单;真删必须显式传 false。父任务会连带其已删子任务。 */
export function purgeTask(taskKey: string, dryRun = true) { return apiPost<TaskPurgeManifest>(`/tasks/${key(taskKey)}/purge?dry_run=${dryRun}`); }
export function copyTask(taskKey: string) { return apiPost<TaskView>(`/tasks/${key(taskKey)}/copy`, {}); }
/** 全局回收站(独立 /recycle-bin 页):跨项目已删任务,权限范围由后端按可见项目过滤。 */
export function listAllDeletedTasks(page = 1, pageSize = 30) {
  return apiGet<DeletedTaskListResponse>(`/tasks/deleted?page=${page}&page_size=${pageSize}`);
}
export function downloadTaskExport(projectKey: string, filters: TaskFilters = {}) {
  const params = filterParams(filters);
  const query = params.toString();
  return apiDownload(`/projects/${key(projectKey)}/tasks/export${query ? `?${query}` : ''}`);
}

export type ImportTasksRequest = { csv_text: string };

export function importTasks(projectKey: string, csvText: string, dryRun = false) {
  return apiPost<ImportResult>(`/projects/${key(projectKey)}/tasks/import?dry_run=${dryRun}`, { csv_text: csvText } satisfies ImportTasksRequest);
}
