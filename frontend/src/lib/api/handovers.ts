import { apiGet, apiPost } from './client';
import type { HandoverView } from './types';
const key = (value: string) => encodeURIComponent(value);
export function listHandovers(taskKey: string) { return apiGet<HandoverView[]>(`/tasks/${key(taskKey)}/handovers`); }
export function createHandover(taskKey: string) { return apiPost<HandoverView>(`/tasks/${key(taskKey)}/handovers`, {}); }
export function deleteHandover(taskKey: string, handoverId: string) { return apiPost<{ message: string }>(`/tasks/${key(taskKey)}/handovers/${key(handoverId)}/delete`, {}); }
