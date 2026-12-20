// promise 式对话框:原生 confirm/prompt/alert 的替代。
// 同一时刻只允许一个对话框,已有对话框打开时后来的调用直接按取消处理。
export type DialogOptions = {
  title: string;
  message?: string;
  confirmLabel?: string;
  danger?: boolean;
};

export type PromptOptions = DialogOptions & {
  label?: string;
  placeholder?: string;
  initial?: string;
};

// 原因选择对话框:预设原因 + 自定义输入,适用于删除/移除需说明原因的场合。
export type ReasonOptions = DialogOptions & {
  reasons: string[];
  // 是否允许自定义填写(默认允许),自定义时以输入内容为准。
  allowCustom?: boolean;
};

// 交接单校验失败弹窗:任务进/出「评审中」被后端拦截时弹出。
// 前端根据已有 handovers 列表判断类型,决定按钮文案。
export type HandoffOptions = {
  title: string;
  message: string;
  // 已存在交接单 → 直接跳 wiki；否则弹窗允许先创建再跳。
  handover: {
    exists: boolean;
    wiki_id?: string;
    round_no?: number;
    missing_section?: 'delivery' | 'review'; // 交付内容空 / 评审结果空
    need_new?: boolean; // 已评审过了,需要新建一轮
  };
  // 跳转后重放的目标状态(页面回来自动切)。可选,不传就只跳转不自动重放。
  pending_status_id?: string;
  pending_task_key?: string;
};

export type HandoffDecision = 'open_wiki' | 'create_and_open' | 'later';

type DialogState =
  | { kind: 'closed' }
  | ({ kind: 'confirm'; resolve: (value: boolean) => void } & DialogOptions)
  | ({ kind: 'prompt'; resolve: (value: string | null) => void } & PromptOptions)
  | ({ kind: 'reason'; resolve: (value: string | null) => void } & ReasonOptions)
  | ({ kind: 'alert'; resolve: () => void } & DialogOptions)
  | ({ kind: 'handoff'; resolve: (value: HandoffDecision) => void } & HandoffOptions);

export const dialog = $state<{ current: DialogState }>({ current: { kind: 'closed' } });

export function confirmDialog(options: DialogOptions): Promise<boolean> {
  if (dialog.current.kind !== 'closed') return Promise.resolve(false);
  return new Promise((resolve) => {
    dialog.current = { kind: 'confirm', ...options, resolve };
  });
}

export function promptDialog(options: PromptOptions): Promise<string | null> {
  if (dialog.current.kind !== 'closed') return Promise.resolve(null);
  return new Promise((resolve) => {
    dialog.current = { kind: 'prompt', ...options, resolve };
  });
}

export function reasonDialog(options: ReasonOptions): Promise<string | null> {
  if (dialog.current.kind !== 'closed') return Promise.resolve(null);
  return new Promise((resolve) => {
    dialog.current = { kind: 'reason', ...options, resolve };
  });
}

export function alertDialog(options: DialogOptions): Promise<void> {
  if (dialog.current.kind !== 'closed') return Promise.resolve();
  return new Promise((resolve) => {
    dialog.current = { kind: 'alert', ...options, resolve };
  });
}

export function handoffDialog(options: HandoffOptions): Promise<HandoffDecision> {
  if (dialog.current.kind !== 'closed') return Promise.resolve('later');
  return new Promise((resolve) => {
    dialog.current = { kind: 'handoff', ...options, resolve };
  });
}

// 共享:从后端错误消息推导 HandoffOptions
export function parseHandoffFailure(msg: string): HandoffOptions | null {
  if (msg.includes('还没有交接单')) {
    return { title: '需要先有交接单', message: msg, handover: { exists: false } };
  }
  if (msg.includes('已经评审过了')) {
    return { title: '需要新建本轮交接单', message: msg, handover: { exists: true, need_new: true } };
  }
  if (msg.includes('「交付内容」')) {
    return { title: '「交付内容」还没写', message: msg, handover: { exists: true, missing_section: 'delivery' } };
  }
  if (msg.includes('「评审结果」')) {
    return { title: '「评审结果」还没写', message: msg, handover: { exists: true, missing_section: 'review' } };
  }
  return null;
}
