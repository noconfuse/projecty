<!--
  公开手册的具体某一页（`/manual/<slug>`）。同样**不在 `(app)` 分组里**，不要求登录。

  `slug` 对不上（或没带）时组件内部会落到第一页 —— 地址是可以随便改的，
  不该因为一个错 slug 就给访客一张空白页。
-->
<script lang="ts">
  import { page } from '$app/state';
  import PublicManualView from '$lib/features/wiki/PublicManualView.svelte';

  const slug = $derived(page.params.slug ?? null);
</script>

<PublicManualView {slug} />
