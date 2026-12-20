import { apiGet, apiPatch, apiPost, apiPut, listAllPages } from './client';
import type { MemberCandidatesResponse, ProjectDepartmentGrantListResponse, ProjectListResponse, ProjectMemberListResponse, ProjectRepo, ProjectStatus, ProjectView, PurgeManifest } from './types';

const key = (value: string) => encodeURIComponent(value);
export function listProjects(page = 1, pageSize = 12, archived?: 'active' | 'archived' | 'all') {
  const qs = new URLSearchParams({ page: String(page), page_size: String(pageSize) });
  if (archived) qs.set('archived', archived);
  return apiGet<ProjectListResponse>(`/projects?${qs}`);
}

/**
 * 逐页翻到 `has_more` 为 false，把**当前用户可见的项目**拉齐（返回数组）。
 *
 * ⚠️ 不要再写 `listProjects(1, 100)` / `listProjects(1, 200)` 冒充「全部项目」：
 *   那只是第 1 页，而且后端 `page_size` 上限就是 100
 *   （`projects/service.rs` 的 `normalized()` 里 `clamp(1, 100)`）——
 *   写 200 也只会拿到 100。项目名映射缺项、下拉选项少几个，就是这么来的。
 *
 * ⚠️⚠️ 要**按 key 取单个项目**，请用 `getProject(projectKey)`（`GET /projects/{project_key}`）。
 *   **绝对不要**「拉列表 + `items.find(p => p.project_key === key)`」——
 *   那等于只在第 1 页里找，找不到就报「项目不存在」，
 *   2026-10-04 的 `projects/[projectKey]/wiki` 就是这么坏掉的。
 */
export function listAllProjects(pageSize = 100): Promise<ProjectView[]> {
  return listAllPages((page, size) => listProjects(page, size), pageSize);
}
export function getProject(projectKey: string) { return apiGet<ProjectView>(`/projects/${key(projectKey)}`); }
export function createProject(input: { project_key: string; name: string; description?: string; primary_department_id?: string }) { return apiPost<ProjectView>('/projects', input); }
export function updateProject(projectKey: string, input: { name?: string; description?: string; primary_department_id?: string | null; expected_updated_at?: string }) { return apiPatch<ProjectView>(`/projects/${key(projectKey)}`, input); }
export function archiveProject(projectKey: string) { return apiPost<ProjectView>(`/projects/${key(projectKey)}/archive`); }
export function restoreProject(projectKey: string) { return apiPost<ProjectView>(`/projects/${key(projectKey)}/restore`); }
export function deleteProject(projectKey: string, reason?: string) { return apiPost<{ message: string }>(`/projects/${key(projectKey)}/delete`, reason ? { reason } : {}); }
/** 回收站「项目」tab:只列已删除的项目(非超管仅列自己作为负责人能恢复的)。 */
export function listDeletedProjects(page = 1, pageSize = 30) {
  return apiGet<ProjectListResponse>(`/projects?deleted=true&archived=all&page=${page}&page_size=${pageSize}`);
}
/** 彻底删除(仅超管)。默认 dry_run=true 只演习返回清单;真删必须显式传 false。 */
export function purgeProject(projectKey: string, dryRun = true) {
  return apiPost<PurgeManifest>(`/projects/${key(projectKey)}/purge?dry_run=${dryRun}`);
}
export function listStatuses(projectKey: string) { return apiGet<ProjectStatus[]>(`/projects/${key(projectKey)}/statuses`); }
export function createStatus(projectKey: string, input: { name: string; category: string }) { return apiPost<ProjectStatus>(`/projects/${key(projectKey)}/statuses`, input); }
export function updateStatus(projectKey: string, statusId: string, input: { name?: string; category?: string; expected_updated_at?: string }) { return apiPatch<ProjectStatus>(`/projects/${key(projectKey)}/statuses/${key(statusId)}`, input); }
export function deleteStatus(projectKey: string, statusId: string) { return apiPost<ProjectStatus[]>(`/projects/${key(projectKey)}/statuses/${key(statusId)}/delete`); }
export function reorderStatuses(projectKey: string, statusIds: string[]) { return apiPatch<ProjectStatus[]>(`/projects/${key(projectKey)}/statuses/order`, { status_ids: statusIds }); }
export function listProjectMembers(projectKey: string) { return apiGet<ProjectMemberListResponse>(`/projects/${key(projectKey)}/members`); }
export function listMemberCandidates(projectKey: string, search: string) { return apiGet<MemberCandidatesResponse>(`/projects/${key(projectKey)}/member-candidates?search=${encodeURIComponent(search)}`); }
export function addProjectMember(projectKey: string, input: { user_id: string; role: string }) { return apiPost<ProjectMemberListResponse>(`/projects/${key(projectKey)}/members`, input); }
export function updateProjectMember(projectKey: string, userId: string, role: string) { return apiPatch<ProjectMemberListResponse>(`/projects/${key(projectKey)}/members/${key(userId)}`, { role }); }
export function revokeProjectMember(projectKey: string, userId: string) { return apiPost<ProjectMemberListResponse>(`/projects/${key(projectKey)}/members/${key(userId)}/revoke`); }
/** 项目绑定的代码仓库地址（成员可读，未绑定时 remote_url 为 null）。 */
export function getProjectRepo(projectKey: string) { return apiGet<ProjectRepo>(`/projects/${key(projectKey)}/repo`); }
/** 设置/覆盖仓库地址（仅项目管理员）。 */
export function setProjectRepo(projectKey: string, remoteUrl: string) { return apiPut<ProjectRepo>(`/projects/${key(projectKey)}/repo`, { remote_url: remoteUrl }); }
export function listDepartmentGrants(projectKey: string) { return apiGet<ProjectDepartmentGrantListResponse>(`/projects/${key(projectKey)}/department-grants`); }
export function grantDepartment(projectKey: string, departmentId: string, role: 'member' | 'viewer') { return apiPost<ProjectDepartmentGrantListResponse>(`/projects/${key(projectKey)}/department-grants`, { department_id: departmentId, role }); }
export function revokeDepartmentGrant(projectKey: string, departmentId: string) { return apiPost<ProjectDepartmentGrantListResponse>(`/projects/${key(projectKey)}/department-grants/${key(departmentId)}/revoke`); }
