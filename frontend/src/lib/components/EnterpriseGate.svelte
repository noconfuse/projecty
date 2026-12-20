<script lang="ts">
  // 企业功能购买门：社区版构建保留入口，点进来显示本组件。
  // 判定真源在后端 /system/capabilities（构建期固化），前端只读结论——
  // 不在这里写死开关，否则改一个布尔就能绕过付费墙。
  import EmptyState from '$lib/components/EmptyState.svelte';

  let {
    title = '企业版功能',
    hint = '开通企业版授权后可查看。',
    actionHref = 'https://github.com/noconfuse/projecty',
    actionLabel = '了解企业版',
  }: {
    title?: string;
    hint?: string;
    actionHref?: string;
    actionLabel?: string;
  } = $props();
</script>

<div class="enterprise-gate">
  <EmptyState icon="key" {title} {hint} {actionHref} {actionLabel} />
</div>

<style>
  .enterprise-gate {
    display: grid;
    place-items: center;
    min-height: 220px;
    border: 1px dashed var(--color-border-weak);
    border-radius: var(--radius-lg);
    background: var(--color-surface-sunken);
  }
</style>
