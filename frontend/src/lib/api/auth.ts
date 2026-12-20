import { apiPost, apiGet, apiPatch } from './client';
import type { MeResponse } from './types';
import type { AuthSession } from '$lib/features/auth/session.svelte';

export function login(account: string, password: string) {
  return apiPost<AuthSession>('/auth/login', { account, password });
}

/**
 * 用一次性票据换浏览器会话 —— 助手内置浏览器免登录。
 * 票由 agentd 拿连接的 API Key 换（`/auth/agent-ticket`），5 分钟、用一次即焚。
 * 签发与兑换见 `backend/src/modules/auth/agent_ticket.rs`。
 */
export function exchangeAgentTicket(ticket: string) {
  return apiPost<AuthSession>('/auth/agent-exchange', { ticket });
}

/** 登录页「演示账号」面板:后端未配置 PROJECTY_DEMO_PASSWORD/PROJECTY_DEMO_ACCOUNTS 时 enabled=false,不渲染。 */
export type DemoAccounts = { enabled: boolean; password?: string; accounts: { account: string; label: string }[] };
export function demoAccounts() {
  return apiGet<DemoAccounts>('/auth/demo-accounts');
}
export function logout(refreshToken: string) {
  return apiPost<{ message: string }>('/auth/logout', { refresh_token: refreshToken });
}
export function me(token?: string) {
  return apiGet<MeResponse>('/me', token);
}

export function updateProfile(display_name: string, email: string | null) {
  return apiPatch<MeResponse>('/me', { display_name, email });
}

export function changePassword(current_password: string, new_password: string) { return apiPatch<{ message: string }>('/me/password', { current_password, new_password }); }

/** 引导进度写入:浅合并顶层键(值为 null 删键) */
export function updateOnboarding(state: Record<string, unknown>) {
  return apiPatch<MeResponse>('/me/onboarding', { state });
}
/** 重播引导:清空进度并把完成时间置回 NULL */
export function resetOnboarding() {
  return apiPost<MeResponse>('/me/onboarding/reset', {});
}
/** 引导完成打点:完成或跳过都调,幂等 */
export function completeOnboarding() {
  return apiPost<MeResponse>('/me/onboarding/done', {});
}
