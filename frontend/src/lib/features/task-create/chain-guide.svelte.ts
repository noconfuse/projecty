// 建项目后的一次性新手引导：带用户在任务页试建一次阶段链。
// 流程：CreateProjectModal 跳 ?guide=chain → tasks 页 start() 显示 GuideTip →
// 用户点「开始」launch() → 当前任务视图 consumeLaunch() 打开新建任务弹窗（直进阶段链表单）→
// 生成成功 / 跳过 / 中途关闭都 dismiss() 收尾。
// 模块级响应式状态：页面、四个任务视图、GuideTip 三处通信的汇合点。
let active = $state(false);
let launching = $state(false);

export const chainGuide = {
  get active() {
    return active;
  },
  get launching() {
    return launching;
  },
  /** 气泡显示中（tasks 页检测到 ?guide=chain 时调用）。 */
  start() {
    active = true;
    launching = false;
  },
  /** 点了「开始」：气泡让位，通知当前视图打开新建任务弹窗。 */
  launch() {
    launching = true;
    active = false;
  },
  /** 视图侧消费「打开弹窗」信号；返回 true 表示本次弹窗由引导触发。 */
  consumeLaunch() {
    if (!launching) return false;
    launching = false;
    return true;
  },
  /** 跳过 / 完成 / 中途关闭：结束引导。 */
  dismiss() {
    active = false;
    launching = false;
  },
};
