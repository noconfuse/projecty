import { apiDelete, apiGet, apiPost } from './client';
import type { ApiKeyView, CreatedApiKey } from './types';

export function listMyApiKeys() { return apiGet<ApiKeyView[]>('/me/api-keys'); }
export function createApiKey(name: string, expires_at: number | null) { return apiPost<CreatedApiKey>('/me/api-keys', expires_at ? { name, expires_at } : { name }); }
export function revokeApiKey(keyId: string) { return apiPost<{ message: string }>(`/me/api-keys/${keyId}/revoke`, {}); }
export function deleteApiKey(keyId: string) { return apiDelete<{ message: string }>(`/me/api-keys/${keyId}`); }
/** 回显某把 Key 的明文（仅本人/超管）。返回 { key }。 */
export function revealApiKey(keyId: string) { return apiGet<{ key: string }>(`/me/api-keys/${keyId}/reveal`); }
/** L2 高危变更审批开关（仅本人/超管）：开启后该 Key 改任务负责人/截止时间/预估工时挂起待审批。 */
export function setApiKeyRequireApproval(keyId: string, enabled: boolean) { return apiPost<{ require_approval_for_high_risk: boolean }>(`/me/api-keys/${keyId}/require-approval`, { enabled }); }
