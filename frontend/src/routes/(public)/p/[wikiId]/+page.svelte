<script lang="ts">
  import { page } from '$app/state';
  import PublicDocView from '$lib/features/wiki/PublicDocView.svelte';

  // 与 `/manual/[slug]` 同一套写法：参数从路由取，交给展示组件。
  const wikiId = $derived(decodeURIComponent(page.params.wikiId ?? ''));
</script>

{#if wikiId}
  <PublicDocView {wikiId} />
{/if}
