// 极简 toast:多实例排队,自动消失。
export type ToastKind = 'error' | 'success' | 'info';
export type Toast = { id: number; kind: ToastKind; text: string; duration: number };

let _id = 0;
const timers = new Map<number, ReturnType<typeof setTimeout>>();

const state = $state<{ items: Toast[] }>({ items: [] });

function push(kind: ToastKind, text: string, duration: number) {
  const id = ++_id;
  state.items.push({ id, kind, text, duration });
  const handle = setTimeout(() => remove(id), duration);
  timers.set(id, handle);
}

export function remove(id: number) {
  state.items = state.items.filter((t) => t.id !== id);
  const h = timers.get(id);
  if (h) { clearTimeout(h); timers.delete(id); }
}

export const toast = {
  state,
  error:   (text: string, duration = 5000)  => push('error', text, duration),
  success: (text: string, duration = 2500)  => push('success', text, duration),
  info:    (text: string, duration = 2000)  => push('info', text, duration),
  remove,
};

/** 展示捕获到的异常:Error 取 message,否则用兜底文案。替代到处复制的 `e instanceof Error ? e.message : '...'` 三元。 */
export function toastErr(e: unknown, fallback: string) {
  toast.error(e instanceof Error ? e.message : fallback);
}
