import { apiGet, apiPost } from './client';

export type KillSwitchStatus = {
  active: boolean;
  reason: string | null;
  by: string | null; // UUID
  at: string | null; // ISO datetime
};

export type ToggleKillSwitchRequest = {
  active: boolean;
  /** 开启时必须填原因, 关闭时可选 */
  reason?: string;
};

/** 查询 Kill Switch 当前状态 (仅超级管理员) */
export function getKillSwitchStatus() {
  return apiGet<KillSwitchStatus>('/admin/kill-switch');
}

/** 开启或关闭 Kill Switch (仅超级管理员) */
export function toggleKillSwitch(req: ToggleKillSwitchRequest) {
  return apiPost<KillSwitchStatus>('/admin/kill-switch', req);
}
