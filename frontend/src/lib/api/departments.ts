import { apiGet, apiPatch, apiPost } from './client';
import type { DepartmentListResponse, DepartmentMemberListResponse, DepartmentView, OrgTreeResponse, ProjectListResponse } from './types';
const key = (value: string) => encodeURIComponent(value);
export function listDepartments(includeDeleted = false) { return apiGet<DepartmentListResponse>(`/departments?include_deleted=${includeDeleted}`); }
/** 我直接所属的部门(创建部门文档时的可选范围) */
export function listMineDepartments() { return apiGet<DepartmentListResponse>('/departments/mine'); }
/**
 * 组织架构**全量**视图:所有部门 + 各自直属成员,**任何登录用户**都能调。
 * ⚠️ 别拿它当 `listDepartments` 的替代 —— 那个回答「我能看的部门」,这个回答
 *    「公司有哪些部门」。当前唯一用途是 wiki 的授权选择器。
 */
export function getOrgTree() { return apiGet<OrgTreeResponse>('/departments/org-tree'); }
export function createDepartment(input: { parent_id?: string | null; name: string; code: string; sort_order?: number }) { return apiPost<DepartmentView>('/departments', input); }
export function updateDepartment(id: string, input: { name?: string; code?: string; sort_order?: number }) { return apiPatch<DepartmentView>(`/departments/${key(id)}`, input); }
export function deleteDepartment(id: string, reason?: string) { return apiPost<{ message: string }>(`/departments/${key(id)}/delete`, reason ? { reason } : {}); }
export function listDepartmentProjects(id: string) { return apiGet<{ department_id: string; items: ProjectListResponse['items'] }>(`/departments/${key(id)}/projects`); }
export function listDepartmentMembers(id: string) { return apiGet<DepartmentMemberListResponse>(`/departments/${key(id)}/users`); }
