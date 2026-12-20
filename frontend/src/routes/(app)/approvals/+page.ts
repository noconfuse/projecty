// L2 审批队列已收进通知中心「待审批」tab（2026-10-14）：审批请求本质是「可操作的通知」，
// 低频消息驱动的队列不占工作台菜单。旧链接/书签 302 到对应 tab。
import { redirect } from '@sveltejs/kit';

export function load() {
  redirect(302, '/notifications?tab=approvals');
}
