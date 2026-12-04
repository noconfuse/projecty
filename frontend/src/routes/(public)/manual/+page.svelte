<!--
  公开手册的入口页（`/manual`）。

  **刻意不在 `(app)` 分组里** —— 与 `/landing` 同一类页面：不套 AppShell、不要求登录。
  落到第一页（`$lib/manual/pages` 清单的第一页就是「01 总览与登录」）。
-->
<script lang="ts">
  import PublicManualView from '$lib/features/wiki/PublicManualView.svelte';
</script>

<PublicManualView />
