import { apiGet, apiPost } from './client';
import type { AuthSession } from '$lib/features/auth/session.svelte';

export type InviteLink = {
  id: string;
  token: string;
  label: string | null;
  department_id: string;
  department_name: string;
  created_by: string;
  created_by_name: string;
  expires_at: string;
  /** 名额上限：默认 1，即一次性链接 */
  max_uses: number;
  use_count: number;
  /** 名额用尽的时刻；一次性链接即被使用的时刻 */
  consumed_at: string | null;
  last_consumed_by_name: string | null;
  revoked_at: string | null;
  created_at: string;
};

export type InviteResolveInfo = {
  label: string | null;
  inviter_name: string;
  department_name: string | null;
  expires_at: string;
  /** 剩余可用名额；1 表示这条链接还能进一个人 */
  remaining_uses: number;
};

export type AcceptInviteResult = {
  department_id: string;
  department_name: string;
  inviter_name: string;
  /** 已经在部门里时为真，此时不占用名额 */
  already_member: boolean;
};

/** 生成邀请链接。maxUses 缺省 1（一次性）；批量入职时显式给到人数。 */
export function createInvite(label: string | null, departmentId: string, maxUses = 1) {
  return apiPost<InviteLink>('/invites', { label, department_id: departmentId, max_uses: maxUses });
}

export function listInvites() {
  return apiGet<{ items: InviteLink[] }>('/invites');
}

export function revokeInvite(id: string) {
  return apiPost<InviteLink>(`/invites/${encodeURIComponent(id)}/revoke`);
}

// 公开端点:被邀请人未登录,resolve/register 不需要 Bearer(client 带了后端也不校验)
export function resolveInvite(token: string) {
  return apiGet<InviteResolveInfo>(`/invites/resolve?token=${encodeURIComponent(token)}`);
}

export function registerByInvite(payload: { token: string; account: string; display_name: string; password: string }) {
  return apiPost<AuthSession>('/invites/register', payload);
}

/** 已登录用户用现有账号接受邀请，不新建账号。 */
export function acceptInvite(token: string) {
  return apiPost<AcceptInviteResult>('/invites/accept', { token });
}
