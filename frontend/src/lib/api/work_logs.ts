import { apiGet, apiPost } from './client';
import type { WorkLogListResponse, WorkLogView } from './types';

export type WorkLogListQuery = {
  project_key?: string;
  project_id?: string;
  task_key?: string;
  user_id?: string;
  date_from?: string;
  date_to?: string;
  page?: number;
  page_size?: number;
};

function listWorkLogs(query: WorkLogListQuery = {}) {
  const params = new URLSearchParams();
  if (query.project_key) params.set('project_key', query.project_key);
  if (query.project_id) params.set('project_id', query.project_id);
  if (query.task_key) params.set('task_key', query.task_key);
  if (query.user_id) params.set('user_id', query.user_id);
  if (query.date_from) params.set('date_from', query.date_from);
  if (query.date_to) params.set('date_to', query.date_to);
  if (query.page) params.set('page', String(query.page));
  if (query.page_size) params.set('page_size', String(query.page_size));
  const qs = params.toString();
  return apiGet<WorkLogListResponse>(`/work-logs${qs ? `?${qs}` : ''}`);
}

export type CreateWorkLogInput = {
  task_key?: string;
  project_key?: string;
  work_date: string; // YYYY-MM-DD
  hours: number;
  description?: string;
};

export function createWorkLog(input: CreateWorkLogInput) {
  return apiPost<WorkLogView>('/work-logs', input);
}

export function listProjectWorkLogs(projectKey: string, query: Omit<WorkLogListQuery, 'project_key'> = {}) {
  return listWorkLogs({ project_key: projectKey, ...query });
}

export function listTaskWorkLogs(taskKey: string, query: { page?: number; page_size?: number } = {}) {
  return listWorkLogs({ task_key: taskKey, ...query });
}
