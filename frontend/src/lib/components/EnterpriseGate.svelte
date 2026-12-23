<script lang="ts">
  // 企业功能购买门：社区版构建保留入口，点进来显示本组件。
  // 判定真源在后端 /system/capabilities（构建期固化），前端只读结论——
  // 不在这里写死开关，否则改一个布尔就能绕过付费墙。
  //
  // 视觉上就是一个普通的空状态（跟「还没有 Webhook 订阅」同一套）：
  // 页面级虚线框 + 图标 + 一行标题 + 一个入口，不套底色、不叠两层框。
  import EmptyState from '$lib/components/EmptyState.svelte';

  let {
    title = '企业版功能',
    actionHref = '/enterprise',
    actionLabel = '了解企业版'
  }: {
    title?: string;
    actionHref?: string;
    actionLabel?: string;
  } = $props();
</script>

<EmptyState icon="key" {title} {actionHref} {actionLabel} />
