import { apiGet, apiPatch, apiPost } from './client';
import type { Period, PeriodListResponse } from './types';
const key = (value: string) => encodeURIComponent(value);
export function listPeriods(projectKey: string) { return apiGet<PeriodListResponse>(`/projects/${key(projectKey)}/periods`); }
export function createPeriod(projectKey: string, input: { name: string; start_date?: string | null; end_date?: string | null }) { return apiPost<Period>(`/projects/${key(projectKey)}/periods`, input); }
export function updatePeriod(id: string, input: { name?: string; start_date?: string | null; end_date?: string | null }) { return apiPatch<Period>(`/periods/${key(id)}`, input); }
export function startPeriod(id: string) { return apiPost<Period>(`/periods/${key(id)}/start`, {}); }
export function closePeriod(id: string) { return apiPost<Period>(`/periods/${key(id)}/close`, {}); }
export function deferPeriodTasks(id: string) { return apiPost<{ deferred: number }>(`/periods/${key(id)}/defer-tasks`, {}); }
export function deletePeriod(id: string, reason?: string) { return apiPost<{ message: string }>(`/periods/${key(id)}/delete`, reason ? { reason } : {}); }
