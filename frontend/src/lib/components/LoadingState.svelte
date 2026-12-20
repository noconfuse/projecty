<script lang="ts">
  // 统一页面加载指示器(居中 spinner + 文案)。
  // 不生成模拟骨架结构,避免随页面 UI 演进失真;job: 页面初次加载时使用。
  let { label = '正在加载…', minHeight = 220 }: {
    label?: string;
    minHeight?: number;
  } = $props();
</script>

<div class="loading-state" style={`min-height:${minHeight}px`} role="status" aria-live="polite">
  <span class="spinner" aria-hidden="true"></span>
  {#if label}<p class="label">{label}</p>{/if}
</div>

<style>
  .loading-state {
    display: grid; place-items: center; align-content: center; gap: 12px;
    width: 100%; padding: 8px;
  }
  .spinner {
    width: 26px; height: 26px;
    border: 3px solid var(--color-border-weak);
    border-top-color: var(--color-primary);
    border-radius: 50%;
    animation: loading-spin 0.8s linear infinite;
  }
  .label { margin: 0; color: var(--color-text-muted); font-size: 12.5px; }
  @keyframes loading-spin {
    to { transform: rotate(360deg); }
  }
</style>