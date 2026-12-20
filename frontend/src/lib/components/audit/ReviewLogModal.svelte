<script lang="ts">
  import Modal from '$lib/components/Modal.svelte';
  import { revertLog } from '$lib/api/audit';
  import { ApiClientError } from '$lib/api/client';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { humanizeAction, humanizeSummary } from './action-labels';
  import type { OperationLog } from '$lib/api/types';

  // 人工纠偏弹窗：只干一件事 —— 撤回 agent 的这次操作（仅项目负责人可用）。
  // 产品上刻意**没有**「标记」下拉：撤回动作本身会产生新的 web 审计记录、
  // 原日志被置为 corrected 并命中 H15 规则，审计闭环已经自带信号,
  // 单人场景下的 5 态标记没有人消费，是伪需求。
  let {
    open = false,
    log = null,
    onClose,
    onReverted,
  }: {
    open?: boolean;
    log: OperationLog | null;
    onClose?: () => void;
    onReverted?: (log: OperationLog) => void;
  } = $props();

  let note = $state('');
  let submitting = $state(false);

  $effect(() => {
    if (open) {
      note = '';
      submitting = false;
    }
  });

  async function submit() {
    if (!log || submitting) return;
    submitting = true;
    try {
      await revertLog(log.id, note);
      toast.success('已撤回，任务恢复到本次操作前的状态');
      onReverted?.(log);
      onClose?.();
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '撤回失败');
    } finally {
      submitting = false;
    }
  }
</script>

<Modal open={open} title="人工纠偏" width={460} onClose={onClose}>
  {#if log}
    <div class="review-wrap">
      <p class="target-line">将撤回以下操作，把任务恢复到本次操作前的状态：</p>
      <div class="target-summary">{log.human_summary ? humanizeSummary(log) : humanizeAction(log).text}</div>

      <label class="note-label" for="review-note">撤回原因（可选）</label>
      <textarea
        id="review-note"
        class="note-input"
        bind:value={note}
        rows={2}
        placeholder="例如：agent 误操作，状态流转不符合预期"
        disabled={submitting}
      ></textarea>

      <p class="hint">撤回会产生一条新的 web 审计记录，原记录标记为「已纠正」。</p>

      <div class="actions">
        <button class="btn btn-secondary btn-sm" type="button" onclick={() => onClose?.()} disabled={submitting}>取消</button>
        <!-- 弹窗确认按钮的项目统一范式:btn-secondary.danger(边框 + 红字);
             无边框的 btn-danger 是列表行内删除专用 -->
        <button class="btn btn-secondary btn-sm danger" type="button" onclick={submit} disabled={submitting}>
          {submitting ? '撤回中…' : '撤回此操作'}
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .review-wrap { display: grid; gap: 10px; }
  .target-line { margin: 0; font-size: 13px; color: var(--color-text-secondary); }
  .target-summary {
    font-size: 13px; color: var(--color-text);
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    padding: 8px 10px; line-height: 1.5; word-break: break-all;
  }
  .note-label { font-size: 12px; color: var(--color-text-muted); }
  .note-input {
    font-size: 12px; padding: 6px 8px;
    border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface); color: var(--color-text);
    font-family: var(--font-ui); resize: vertical; min-height: 48px; line-height: 1.5;
  }
  .note-input:disabled { opacity: 0.6; cursor: not-allowed; }
  .hint { margin: 0; font-size: 11px; color: var(--color-text-muted); line-height: 1.4; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; }
</style>
