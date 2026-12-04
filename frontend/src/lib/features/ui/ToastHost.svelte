<script lang="ts">
  import { toast, remove } from '$lib/features/ui/toast.svelte';
</script>

{#if toast.state.items.length}
  <div class="toast-stack" aria-live="polite" aria-atomic="true">
    {#each toast.state.items as t (t.id)}
      <div class="toast-item kind-{t.kind}" role={t.kind === 'error' ? 'alert' : 'status'}>
        <span class="toast-dot" aria-hidden="true"></span>
        <span class="toast-text">{t.text}</span>
        <button class="toast-close" type="button" aria-label="关闭" onclick={() => remove(t.id)}>×</button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .toast-stack {
    position: fixed; bottom: 20px; left: 50%; transform: translateX(-50%); z-index: 2000;
    display: grid; gap: 8px; width: min(100%, 420px); pointer-events: none;
  }
  .toast-item {
    display: flex; align-items: center; gap: 10px; pointer-events: auto;
    padding: 10px 12px; border-radius: var(--radius-md);
    background: var(--color-surface); border: 1px solid var(--color-border);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
    animation: toast-in 180ms ease-out;
    font-size: 13px; color: var(--color-text);
  }
  .toast-dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
  .toast-text { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .toast-close { border: 0; background: transparent; cursor: pointer; color: var(--color-text-muted); font-size: 16px; line-height: 1; padding: 0 2px; }
  .toast-close:hover { color: var(--color-text); }

  .toast-item.kind-error   .toast-dot { background: var(--color-danger); }
  .toast-item.kind-success .toast-dot { background: var(--color-success); }
  .toast-item.kind-info    .toast-dot { background: var(--color-primary); }

  @keyframes toast-in {
    from { transform: translateY(8px); opacity: 0; }
    to   { transform: translateY(0);   opacity: 1; }
  }
</style>
