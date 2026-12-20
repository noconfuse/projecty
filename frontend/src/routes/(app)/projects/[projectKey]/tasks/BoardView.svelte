<script lang="ts">
  import type { Snippet } from 'svelte';
  import Board from '$lib/features/board/Board.svelte';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import TaskCreateModal from '$lib/features/task-create/TaskCreateModal.svelte';
  import TaskPageHead from './TaskPageHead.svelte';
  import { chainGuide } from '$lib/features/task-create/chain-guide.svelte';

  interface Props {
    projectKey: string;
    /** 视图切换分段控件,由 tasks 外壳提供,渲染在页头 meta 行首位。 */
    viewSwitch: Snippet;
    /** 由外层读 URL ?label=<id> 传入,作为看板标签筛选初值(「查看全链」入口)。 */
    initialLabelId?: string;
  }

  let { projectKey, viewSwitch, initialLabelId }: Props = $props();

  let board = $state<Board | undefined>(undefined);
  let createOpen = $state(false);
  // 阶段链新手引导：气泡点「开始」后由当前视图打开新建任务弹窗，直进阶段链表单。
  let guideMode = $state(false);
  $effect(() => {
    if (chainGuide.consumeLaunch()) {
      guideMode = true;
      createOpen = true;
    }
  });
  const stats = $derived(
    board?.getStats() ?? { total: 0, inProgress: 0, done: 0, overdue: 0 }
  );

  bindReload(() => void board?.reload());
</script>

<TaskPageHead
  {projectKey}
  {stats}
  {viewSwitch}
  oncreate={() => (createOpen = true)}
  onchanged={() => void board?.reload()}
/>

<Board bind:this={board} {projectKey} {initialLabelId} />

<!-- ⚠️ `{#key}` 必留：弹窗的 `loaded` 只在**首次打开**拉一次下拉，而本视图在 `[projectKey]`
     路由下会被 SvelteKit 复用 ⇒ 换项目不重建就会拿到上一个项目的周期 / 成员。 -->
{#key projectKey}
  <TaskCreateModal
    {projectKey}
    open={createOpen}
    initialMode={guideMode ? 'chain' : undefined}
    onClose={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); }}
    onCreated={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); void board?.reload(); }}
  />
{/key}

<!-- .page-head / .meta-row / .meta-item / .sep 已统一在 components.css,统计数字着色在 TaskStats 内。 -->
