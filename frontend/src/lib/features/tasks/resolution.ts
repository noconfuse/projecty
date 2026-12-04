// 关闭结论的取值与「关缺陷前必须先表态」的前端入口。
//
// 后端不再为缺失的关闭结论代填 `fixed`：不给结论，缺陷进不了完成列。
// 所以凡是能让缺陷落到完成列的入口（详情页换状态、看板拖拽、子任务打勾），
// 都要先问一次结论；用户取消就中止流转，不能替人决定。
import { reasonDialog } from '$lib/features/ui/dialog.svelte';

export const RESOLUTION_CHOICES = [
  { value: 'fixed', label: '已修复' },
  { value: 'deferred', label: '暂缓' },
  { value: 'wontfix', label: '不予修复' },
  { value: 'duplicate', label: '重复' },
  { value: 'unreproducible', label: '无法复现' },
] as const;

/**
 * 缺陷进完成列前询问关闭结论。
 *
 * @returns undefined = 这次流转不需要结论；null = 用户取消，调用方必须中止；string = 选定的结论
 */
export async function askResolution(
  taskType: string | undefined,
  targetCategory: string | undefined,
  currentResolution?: string | null
): Promise<string | null | undefined> {
  if (taskType !== 'bug' || targetCategory !== 'done' || currentResolution) return undefined;
  const picked = await reasonDialog({
    title: '关闭结论',
    message: '这个缺陷是怎么收场的？结论会进缺陷统计，所以不能空着关。',
    reasons: RESOLUTION_CHOICES.map((choice) => choice.label),
    allowCustom: false,
    confirmLabel: '关闭缺陷',
  });
  if (picked == null) return null;
  return RESOLUTION_CHOICES.find((choice) => choice.label === picked)?.value ?? null;
}
