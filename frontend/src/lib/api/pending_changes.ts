import { apiGet, apiPost } from './client';
import type { PendingChangeView } from './types';

/** L2 高危变更审批单：列表（默认只看待审批，status=all 全量）。可见性=我发起的 ∪ 我管理的项目。 */
export function listPendingChanges(status: 'pending' | 'all' = 'pending') {
  return apiGet<{ items: PendingChangeView[] }>(`/pending-changes?status=${status}`);
}

/** 批准：变更立即以发起人身份落库（挂单期间任务被改过会 409）。 */
export function approvePendingChange(changeId: string, note?: string) {
  return apiPost<PendingChangeView>(`/pending-changes/${changeId}/approve`, note ? { note } : {});
}

/** 拒绝：变更不落库，note 会写进给发起人的通知。 */
export function rejectPendingChange(changeId: string, note?: string) {
  return apiPost<PendingChangeView>(`/pending-changes/${changeId}/reject`, note ? { note } : {});
}
