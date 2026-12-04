import type { MeResponse, ProjectMember, ProjectRole, TaskView } from '$lib/api/types';

/**
 * 任务操作的门禁判据 —— 全仓唯一出口。
 *
 * ⚠️ 这些判据**必须与后端一致**；前端只是提前隐藏入口，服务端仍是最终裁决：
 *   `backend/src/domain/permissions.rs` —— `can_read_project` = Viewer+、
 *   `require_task_write` = Member+、`require_project_manager` = Manager+；
 *   超管旁路只在 `application/authz::effective_project_role` 里。
 *
 * 2026-10-04 收口：此前这段 `members.find(…).user_id === me.id)?.role` + `meStore.isAdmin || …`
 * 在 5 个文件里**手抄了 12 遍**（详情页 4 / ListView 2 / TimelineView 2 / Board 3 / 新建任务弹窗 1），
 * 实际只有 3 条不同的判据。改一条要一次改 12 处，是这一支会漂的根因。
 *
 * ⚠️ 调用方要保证 `members` 比被门禁的渲染先到 —— 否则管理按钮首帧会闪一下。
 */

/** 取当前用户在某项目里的角色；不在项目里（或未登录）返回 undefined。 */
export function projectRoleOf(me: MeResponse | null, members: ProjectMember[]): ProjectRole | undefined {
  return me ? members.find((member) => member.user_id === me.id)?.role : undefined;
}

/**
 * 流转豁免：超管或项目管理员。
 * 用于「不受负责人 / 评审人限制」的场景 —— 改状态、拖拽、把任务建在完成列。
 */
export function isFlowExempt(me: MeResponse | null, members: ProjectMember[]): boolean {
  return me?.system_role === 'super_admin' || projectRoleOf(me, members) === 'manager';
}

/** 删除任务：豁免，或本人就是任务创建人。 */
export function canDeleteTask(
  me: MeResponse | null,
  members: ProjectMember[],
  task: Pick<TaskView, 'reporter_id'>
): boolean {
  return isFlowExempt(me, members) || task.reporter_id === me?.id;
}

/** 任务写权限：豁免，或本项目 Member（Viewer 只读）。复制任务、写自定义字段值都走这条。 */
export function canWriteTask(me: MeResponse | null, members: ProjectMember[]): boolean {
  return isFlowExempt(me, members) || projectRoleOf(me, members) === 'member';
}

/**
 * 项目成员里**仍然生效**的那些 —— 全仓唯一出口。
 * 过滤两类:
 *   1. `revoked_at` 非空:已被移出项目(后端故意保留该行供审计,约定消费方自己滤);
 *   2. `is_active === false`:账号已停用 —— 停用的账号仍是项目成员(历史任务上名字要正常显示),
 *      但给一个登不上来的人派活/指派评审没有意义,候选下拉和筛选项里不该出现。
 *
 * ⚠️ **只用在「候选项 / 筛选项」上。** 下面两种地方**不能**用它:
 *    · 姓名反查(`memberName` / `actorName`)—— 任务可能指派给一个后来被移出/停用的人,
 *      滤掉他就连名字都显示不出来;
 *    · 「当前这个人是不是成员」的判据(`projectRoleOf` / `canWriteTask`)—— 那是另一套口径。
 *    `MemberPicker` 里就是「候选用它、已选中的名字不用它」,别图省事整个换掉。
 */
export function activeMembers(members: readonly ProjectMember[]): ProjectMember[] {
  return members.filter((member) => !member.revoked_at && member.is_active);
}
