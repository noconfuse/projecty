import { apiDelete, apiDownload, apiGet, apiPatch, apiPost, apiUpload } from './client';
import { DOWNLOAD_TIMEOUT_MS } from './requestCore';
import type { MentionableListResponse, UserImportReport, UserListResponse, UserView } from './types';

const key = (value: string) => encodeURIComponent(value);

export type UserListQuery = { search?: string; department_id?: string; include_inactive?: boolean; page?: number; page_size?: number };

export function listUsers(query: UserListQuery = {}) {
  const params = new URLSearchParams();
  if (query.search) params.set('search', query.search);
  if (query.department_id) params.set('department_id', query.department_id);
  if (query.include_inactive) params.set('include_inactive', 'true');
  if (query.page) params.set('page', String(query.page));
  if (query.page_size) params.set('page_size', String(query.page_size));
  const qs = params.toString();
  return apiGet<UserListResponse>(`/users${qs ? `?${qs}` : ''}`);
}

export function createUser(input: { account: string; password: string; display_name: string; system_role?: 'user' | 'super_admin'; department_ids?: string[] }) {
  return apiPost<UserView>('/users', input);
}

export function updateUser(id: string, input: { display_name?: string; is_active?: boolean; password?: string; department_ids?: string[] }) {
  return apiPatch<UserView>(`/users/${key(id)}`, input);
}

/**
 * 删除用户。⚠️ 后端是**软删**（置 `deleted_at`）：账号不能再登录、从列表里消失，
 * 但历史记录（任务、评论、文档、审计）都还在，名字仍解析得出来。仅超级管理员可调。
 */
export function deleteUser(id: string) {
  return apiDelete<null>(`/users/${key(id)}`);
}

/**
 * 「可提及的人」—— 文档正文 `@人` 的候选池。
 * ⚠️ 别换回 `getOrgTree()`：那个接口的成员是从**部门归属**推出来的，没分配部门的人不在里面
 *    （dev 库实测 21 个账号只覆盖 7 个）。
 * ⚠️ 任何登录用户都能调（不像 `listUsers` 要超管）。
 */
export function listMentionableUsers() {
  return apiGet<MentionableListResponse>('/users/mentionable');
}

export function importUsers(file: File) {
  const form = new FormData();
  form.append('file', file);
  return apiUpload<UserImportReport>('/users/import', form, DOWNLOAD_TIMEOUT_MS);
}

export function downloadUserTemplate() {
  return apiDownload('/users/import-template');
}
