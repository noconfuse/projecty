<script lang="ts">
  // 对话框宿主:挂在 (app) 布局,把 dialog store 的当前状态渲染成 Modal。
  import Modal from '$lib/components/Modal.svelte';
  import { dialog, type DialogOptions } from '$lib/features/ui/dialog.svelte';

  let promptValue = $state('');
  let inputElement = $state<HTMLInputElement | null>(null);
  let selectedReason = $state('');
  let customReason = $state('');
  let customMode = $state(false);

  const current = $derived(dialog.current);

  const handoffPrimaryLabel = $derived.by(() => {
    if (current.kind !== 'handoff') return '确定';
    if (current.handover.exists) {
      return current.handover.need_new ? '新建本轮交接单 →' : '去写交接单 →';
    }
    return '创建交接单并跳转 →';
  });

  const confirmButton = $derived.by(() => {
    if (current.kind === 'closed') return { danger: false, label: '确定' };
    if (current.kind === 'handoff') return { danger: false, label: handoffPrimaryLabel };
    return { danger: (current as DialogOptions).danger, label: (current as DialogOptions).confirmLabel ?? (current.kind === 'alert' ? '知道了' : '确定') };
  });

  $effect(() => {
    if (current.kind === 'prompt') {
      promptValue = current.initial ?? '';
      queueMicrotask(() => inputElement?.focus());
    } else if (current.kind === 'reason') {
      selectedReason = '';
      customReason = '';
      customMode = false;
    }
  });

  function dismiss() {
    if (current.kind === 'confirm') current.resolve(false);
    else if (current.kind === 'prompt') current.resolve(null);
    else if (current.kind === 'reason') current.resolve(null);
    else if (current.kind === 'alert') current.resolve();
    else if (current.kind === 'handoff') current.resolve('later');
    dialog.current = { kind: 'closed' };
  }

  function accept() {
    if (current.kind === 'confirm') current.resolve(true);
    else if (current.kind === 'prompt') current.resolve(promptValue);
    else if (current.kind === 'reason') current.resolve(customMode ? customReason.trim() : selectedReason);
    else if (current.kind === 'alert') current.resolve();
    else if (current.kind === 'handoff') {
      // handoff 的 accept 语义:有交接单且本轮还能用就打开;没有交接单、或已评审过需要新建一轮,都创建再打开。
      if (current.handover.exists && !current.handover.need_new) current.resolve('open_wiki');
      else current.resolve('create_and_open');
    }
    dialog.current = { kind: 'closed' };
  }
</script>

<Modal open={current.kind !== 'closed'} title={current.kind === 'closed' ? '' : current.title} onClose={dismiss}>
  {#if current.kind === 'confirm' || current.kind === 'alert'}
    {#if current.message}<p class="dialog-message">{current.message}</p>{/if}
  {:else if current.kind === 'prompt'}
    {#if current.message}<p class="dialog-message">{current.message}</p>{/if}
    {#if current.label}<label class="dialog-label" for="dialog-input">{current.label}</label>{/if}
    <input
      id="dialog-input"
      class="dialog-input"
      bind:this={inputElement}
      bind:value={promptValue}
      placeholder={current.placeholder ?? ''}
      onkeydown={(event) => { if (event.key === 'Enter') accept(); }}
    />
  {:else if current.kind === 'reason'}
    {#if current.message}<p class="dialog-message">{current.message}</p>{/if}
    <div class="reason-options">
      {#each current.reasons as reason (reason)}
        <button
          type="button"
          class="reason-option"
          class:selected={!customMode && selectedReason === reason}
          onclick={() => { customMode = false; selectedReason = reason; }}
        >{reason}</button>
      {/each}
      {#if current.allowCustom !== false}
        <button
          type="button"
          class="reason-option"
          class:selected={customMode}
          onclick={() => { customMode = true; queueMicrotask(() => inputElement?.focus()); }}
        >自定义…</button>
      {/if}
    </div>
    {#if customMode}
      <input
        id="dialog-input"
        class="dialog-input"
        bind:this={inputElement}
        bind:value={customReason}
        placeholder="填写原因"
        onkeydown={(event) => { if (event.key === 'Enter') accept(); }}
      />
    {/if}
  {:else if current.kind === 'handoff'}
    <div class="handoff-body">
      <p class="dialog-message">{current.message}</p>
      <div class="handoff-summary">
        {#if current.handover.exists}
          <span class="chip chip-ok">第 {current.handover.round_no} 轮 · 交接单已存在</span>
          {#if current.handover.need_new}
            <span class="chip chip-warn">已评审过，需要新建一轮</span>
          {:else if current.handover.missing_section === 'delivery'}
            <span class="chip chip-warn">「交付内容」小节是空的</span>
          {:else if current.handover.missing_section === 'review'}
            <span class="chip chip-warn">「评审结果」小节是空的</span>
          {/if}
        {:else}
          <span class="chip chip-warn">还没有交接单</span>
        {/if}
      </div>
    </div>
  {/if}
  {#snippet footer()}
    {#if current.kind === 'confirm' || current.kind === 'prompt' || current.kind === 'reason'}
      <button class="btn btn-secondary" type="button" onclick={dismiss}>取消</button>
    {:else if current.kind === 'handoff'}
      <button class="btn btn-secondary" type="button" onclick={dismiss}>等下再说</button>
    {/if}
    <button
      class={confirmButton.danger ? 'btn btn-secondary danger' : 'btn btn-primary'}
      type="button"
      disabled={current.kind === 'reason' && !customMode && !selectedReason}
      onclick={accept}
    >
      {current.kind === 'handoff' ? handoffPrimaryLabel : confirmButton.label}
    </button>
  {/snippet}
</Modal>

<style>
  .dialog-message { margin: 0; white-space: pre-wrap; }
  .dialog-label { display: block; margin: 12px 0 6px; color: var(--color-text-secondary); font-size: 13px; font-weight: 500; }
  .dialog-input { width: 100%; }
  .reason-options { display: flex; flex-wrap: wrap; gap: 8px; margin: 12px 0 8px; }
  .reason-option {
    padding: 5px 12px; border: 1px solid var(--color-border); border-radius: var(--radius-md);
    background: transparent; color: var(--color-text-secondary); font-size: 12.5px; cursor: pointer;
    transition: border-color var(--transition-fast), color var(--transition-fast), background-color var(--transition-fast);
  }
  .reason-option:hover { border-color: var(--color-primary); color: var(--color-text); }
  .reason-option.selected { border-color: var(--color-primary); background: var(--color-primary-soft); color: var(--color-primary-strong); }

  /* ── 交接单弹窗 ── */
  .handoff-body { display: grid; gap: 10px; }
  .handoff-summary { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip {
    padding: 2px 10px; border-radius: 999px; font-size: 12px; font-weight: 500;
  }
  .chip-ok { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .chip-warn { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
</style>
