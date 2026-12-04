<script lang="ts">
  import { page as pageState } from '$app/state';
  import { onMount } from 'svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listAllDeletedTasks, purgeTask, restoreTask } from '$lib/api/tasks';
  import { listDeletedProjects, purgeProject, restoreProject } from '$lib/api/projects';
  import type { DeletedTaskItem, ProjectView, PurgeTableCount } from '$lib/api/types';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import Modal from '$lib/components/Modal.svelte';

  // 独立回收站(侧栏「系统」组):任务 tab = 跨项目已删任务(后端按可见项目过滤,超管全量);
  // 项目 tab = 已删项目(恢复需项目管理员,彻底删除仅超管)。项目内任务回收站弹窗保留不动 ——
  // 那是删除现场的高频补救,这里是低频的统一入口。
  type Tab = 'tasks' | 'projects';

  const PAGE_SIZE = 30;
  let activeTab = $state<Tab>('tasks');

  // —— 任务 tab ——
  let tasks = $state<DeletedTaskItem[]>([]);
  let taskPage = $state(1);
  let taskTotal = $state(0);
  let taskHasMore = $state(false);
  let tasksLoading = $state(true);
  let tasksLoaded = $state(false); // 切 tab 只切视图,另一个 tab 首次落地才补拉(与通知页同约定)
  let restoringTaskKey = $state<string | null>(null);

  // —— 项目 tab ——
  let projects = $state<ProjectView[]>([]);
  let projectPage = $state(1);
  let projectTotal = $state(0);
  let projectHasMore = $state(false);
  let projectsLoading = $state(false);
  let projectsLoaded = $state(false);
  let restoringProjectKey = $state<string | null>(null);

  // —— 彻底删除(仅超管):弹窗先 dry-run 拿清单,确认后才真删。任务/项目共用一套弹窗 ——
  const isAdmin = $derived(meStore.isAdmin);
  type PurgeTarget =
    | { kind: 'task'; id: string; key: string; title: string }
    | { kind: 'project'; id: string; key: string; name: string };
  let purgeOpen = $state(false);
  let purgeTarget = $state<PurgeTarget | null>(null);
  // 两种 manifest 的清单部分同型,弹窗只关心这两列,其余字段各自进文案。
  let purgeManifest = $state<{ tables: PurgeTableCount[]; total_rows: number } | null>(null);
  let purgeSubtaskCount = $state(0); // 任务 purge 连带删除的已删子任务数
  let purgeLoading = $state(false); // dry-run 请求中
  let purging = $state(false); // 真删请求中

  // 只展示有行的表:零行占绝大多数,纯噪音;总行数在警告文案里。
  const purgeRows = $derived((purgeManifest?.tables ?? []).filter((row) => row.count > 0));

  async function loadTasks(targetPage = 1) {
    tasksLoading = true;
    try {
      const response = await listAllDeletedTasks(targetPage, PAGE_SIZE);
      tasks = response.data.items;
      taskPage = response.data.page;
      taskTotal = response.data.total;
      taskHasMore = response.data.has_more;
      tasksLoaded = true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '已删除任务加载失败');
    } finally {
      tasksLoading = false;
    }
  }

  async function loadProjects(targetPage = 1) {
    projectsLoading = true;
    try {
      const response = await listDeletedProjects(targetPage, PAGE_SIZE);
      projects = response.data.items;
      projectPage = response.data.page;
      projectTotal = response.data.total;
      projectHasMore = response.data.has_more;
      projectsLoaded = true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '已删除项目加载失败');
    } finally {
      projectsLoading = false;
    }
  }

  function switchTab(tab: Tab) {
    activeTab = tab;
    if (tab === 'tasks' && !tasksLoaded) void loadTasks(1);
    if (tab === 'projects' && !projectsLoaded) void loadProjects(1);
  }

  async function restoreTaskRow(item: DeletedTaskItem) {
    restoringTaskKey = item.task_key;
    try {
      await restoreTask(item.task_key);
      tasks = tasks.filter((row) => row.id !== item.id);
      taskTotal = Math.max(0, taskTotal - 1);
      toast.success(`已恢复 ${item.task_key}`);
      // 本页被恢复空了就退一页,否则会停在一个 0 行的空白页上。
      if (tasks.length === 0 && taskPage > 1) await loadTasks(taskPage - 1);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务恢复失败');
    } finally {
      restoringTaskKey = null;
    }
  }

  async function restoreProjectRow(item: ProjectView) {
    restoringProjectKey = item.project_key;
    try {
      await restoreProject(item.project_key);
      projects = projects.filter((row) => row.id !== item.id);
      projectTotal = Math.max(0, projectTotal - 1);
      toast.success(`已恢复项目 ${item.project_key}`);
      if (projects.length === 0 && projectPage > 1) await loadProjects(projectPage - 1);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '项目恢复失败');
    } finally {
      restoringProjectKey = null;
    }
  }

  // 点「永久删除」不直接删:先 dry-run 把「会删掉什么」摆出来,确认后才走真删。
  async function openPurge(target: PurgeTarget) {
    purgeTarget = target;
    purgeOpen = true;
    purgeManifest = null;
    purgeSubtaskCount = 0;
    purgeLoading = true;
    try {
      if (target.kind === 'task') {
        const manifest = (await purgeTask(target.key, true)).data;
        purgeManifest = manifest;
        purgeSubtaskCount = manifest.subtask_count;
      } else {
        purgeManifest = (await purgeProject(target.key, true)).data;
      }
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '演习统计失败');
      purgeOpen = false;
      purgeTarget = null;
    } finally {
      purgeLoading = false;
    }
  }

  function closePurge() {
    if (purging) return;
    purgeOpen = false;
    purgeTarget = null;
    purgeManifest = null;
  }

  async function confirmPurge() {
    if (!purgeTarget) return;
    const target = purgeTarget;
    purging = true;
    try {
      if (target.kind === 'task') {
        await purgeTask(target.key, false);
        tasks = tasks.filter((row) => row.id !== target.id);
        taskTotal = Math.max(0, taskTotal - 1);
      } else {
        await purgeProject(target.key, false);
        projects = projects.filter((row) => row.id !== target.id);
        projectTotal = Math.max(0, projectTotal - 1);
      }
      toast.success(`已彻底删除${target.kind === 'task' ? '任务' : '项目'} ${target.key}`);
      purgeOpen = false;
      purgeTarget = null;
      purgeManifest = null;
      // 本页被删空了就退一页,否则会停在一个 0 行的空白页上。
      if (target.kind === 'task' && tasks.length === 0 && taskPage > 1) await loadTasks(taskPage - 1);
      if (target.kind === 'project' && projects.length === 0 && projectPage > 1) await loadProjects(projectPage - 1);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '彻底删除失败');
    } finally {
      purging = false;
    }
  }

  onMount(() => {
    // 深链:?tab=projects 直接落到项目 tab(通知中心等入口用)
    if (pageState.url.searchParams.get('tab') === 'projects') activeTab = 'projects';
    if (activeTab === 'tasks') void loadTasks(1);
    else void loadProjects(1);
  });
</script>

<PageHeader
  title="回收站"
  description={activeTab === 'tasks'
    ? `共 ${taskTotal} 条已删除任务 · 恢复后回到原项目状态列`
    : `共 ${projectTotal} 个已删除项目 · 恢复后其任务与文档随之可用`}
>
  {#snippet titleActions()}
    <div class="page-tabs" role="tablist" aria-label="回收站视图切换">
      <button class:active={activeTab === 'tasks'} role="tab" aria-selected={activeTab === 'tasks'} type="button" onclick={() => switchTab('tasks')}>任务</button>
      <button class:active={activeTab === 'projects'} role="tab" aria-selected={activeTab === 'projects'} type="button" onclick={() => switchTab('projects')}>项目</button>
    </div>
  {/snippet}
</PageHeader>

{#if activeTab === 'tasks'}
  {#if tasksLoading && !tasksLoaded}
    <LoadingState label="正在加载已删除任务…" />
  {:else if !tasks.length}
    <EmptyState title="回收站是空的" icon="inbox" />
  {:else}
    <section class="panel">
      {#each tasks as item (item.id)}
        <div class="row">
          <div class="row-main">
            <div class="row-title">
              <code>{item.task_key}</code>
              <span class="title" title={item.title}>{item.title}</span>
            </div>
            <small>
              {item.project_name} · {item.status_name}
              {item.deleted_at ? ` · 删除于 ${new Date(item.deleted_at).toLocaleString('zh-CN')}` : ''}
              {item.deleted_by_name ? ` · 由 ${item.deleted_by_name} 删除` : ''}
              {item.delete_reason ? ` · 原因:${item.delete_reason}` : ''}
            </small>
          </div>
          <button
            class="text-button restore-button"
            type="button"
            disabled={restoringTaskKey === item.task_key}
            onclick={() => restoreTaskRow(item)}
          >
            {restoringTaskKey === item.task_key ? '恢复中…' : '恢复'}
          </button>
          {#if isAdmin}
            <button
              class="text-button danger purge-button"
              type="button"
              onclick={() => openPurge({ kind: 'task', id: item.id, key: item.task_key, title: item.title })}
            >永久删除</button>
          {/if}
        </div>
      {/each}
    </section>
    <Pager page={taskPage} hasMore={taskHasMore} loading={tasksLoading} onpage={(p) => void loadTasks(p)} />
  {/if}
{:else}
  {#if projectsLoading && !projectsLoaded}
    <LoadingState label="正在加载已删除项目…" />
  {:else if !projects.length}
    <EmptyState title="没有已删除的项目" icon="inbox" />
  {:else}
    <section class="panel">
      {#each projects as item (item.id)}
        <div class="row">
          <div class="row-main">
            <div class="row-title">
              <code>{item.project_key}</code>
              <span class="title" title={item.name}>{item.name}</span>
            </div>
            <small>
              {item.deleted_at ? `删除于 ${new Date(item.deleted_at).toLocaleString('zh-CN')}` : ''}
              {item.delete_reason ? ` · 原因:${item.delete_reason}` : ''}
            </small>
          </div>
          <button
            class="text-button restore-button"
            type="button"
            disabled={restoringProjectKey === item.project_key}
            onclick={() => restoreProjectRow(item)}
          >
            {restoringProjectKey === item.project_key ? '恢复中…' : '恢复'}
          </button>
          {#if isAdmin}
            <button
              class="text-button danger purge-button"
              type="button"
              onclick={() => openPurge({ kind: 'project', id: item.id, key: item.project_key, name: item.name })}
            >永久删除</button>
          {/if}
        </div>
      {/each}
    </section>
    <Pager page={projectPage} hasMore={projectHasMore} loading={projectsLoading} onpage={(p) => void loadProjects(p)} />
  {/if}
{/if}

<!-- 彻底删除:先展示 dry-run 清单(演习),用户确认后才真删。任务/项目共用,文案按目标区分。 -->
<Modal
  open={purgeOpen}
  title={`彻底删除${purgeTarget?.kind === 'task' ? '任务' : '项目'} ${purgeTarget?.key ?? ''}`}
  width={520}
  onClose={closePurge}
>
  {#if purgeLoading}
    <p class="purge-hint">正在演习统计将删除的数据…</p>
  {:else if purgeManifest && purgeTarget}
    <p class="purge-warning">
      {#if purgeTarget.kind === 'task'}
        <strong>不可恢复</strong>：任务「{purgeTarget.title}」{purgeSubtaskCount > 0 ? `及其 ${purgeSubtaskCount} 个子任务` : ''}将被彻底删除。
      {:else}
        <strong>不可恢复</strong>：项目「{purgeTarget.name}」及其全部内容将被彻底删除。
      {/if}
    </p>
    {#if purgeRows.length}
      <div class="purge-tables">
        {#each purgeRows as row (row.table)}
          <div class="purge-table-row">
            <code>{row.table}</code>
            {#if row.cascade}<span class="cascade-badge">级联</span>{/if}
            <span class="purge-count">{row.count} 行</span>
          </div>
        {/each}
      </div>
    {:else}
      <p class="purge-hint">没有残留业务数据,删除的主要是{purgeTarget.kind === 'task' ? '任务' : '项目'}本身。</p>
    {/if}
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary btn-sm" type="button" onclick={closePurge} disabled={purging}>取消</button>
    <button class="btn btn-secondary btn-sm danger" type="button" disabled={purgeLoading || purging || !purgeManifest} onclick={confirmPurge}>
      {purging ? '删除中…' : '确认彻底删除'}
    </button>
  {/snippet}
</Modal>

<style>
  /* 页面级 tab(标题栏右侧下划线样式):与通知页同一套 —— tab 切页面内容,
     区别于 meta 行 .segmented 过滤器(过滤当前列表),两者不是一个层级。 */
  .page-tabs { display: flex; align-items: center; gap: 2px; }
  .page-tabs button {
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    padding: 6px 10px;
    font-size: 13px;
    color: var(--color-text-muted);
    cursor: pointer;
    transition: color var(--transition-fast), border-color var(--transition-fast);
  }
  .page-tabs button:hover { color: var(--color-text); }
  .page-tabs button.active { color: var(--color-primary-strong); border-bottom-color: var(--color-primary); font-weight: 500; }

  /* 行结构复刻项目内回收站弹窗的 recycle-row 模式(key + 标题 / 元信息小字 / 右侧恢复) */
  .panel { background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); overflow: hidden; }
  .row { display: flex; align-items: center; gap: 12px; padding: 11px 14px; border-top: 1px solid var(--color-border-weak); }
  .row:first-child { border-top: 0; }
  .row-main { display: grid; gap: 3px; flex: 1; min-width: 0; }
  .row-title { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .row-title code { font-family: var(--font-mono); font-size: 12px; color: var(--color-primary-strong); flex: none; }
  .row-title .title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; }
  .row-main small { color: var(--color-text-muted); font-size: 11px; }
  .restore-button { color: var(--color-primary-strong); white-space: nowrap; flex: none; }
  .purge-button { white-space: nowrap; flex: none; }

  .purge-hint { margin: 0 0 10px; color: var(--color-text-muted); font-size: 12px; }
  .purge-warning { margin: 0 0 10px; font-size: 13px; line-height: 1.6; color: var(--color-text-secondary); }
  .purge-warning strong { color: var(--color-danger); font-weight: 600; }
  .purge-tables { display: grid; max-height: 40vh; overflow-y: auto; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); padding: 4px 10px; }
  .purge-table-row { display: flex; align-items: center; gap: 8px; padding: 5px 0; border-top: 1px solid var(--color-border-weak); font-size: 12px; }
  .purge-table-row:first-child { border-top: 0; }
  .purge-table-row code { font-family: var(--font-mono); font-size: 12px; color: var(--color-text); }
  .cascade-badge { flex: none; padding: 0 5px; border-radius: var(--radius-sm); background: var(--color-surface-sunken); color: var(--color-text-muted); font-size: 11px; line-height: 16px; }
  .purge-count { margin-left: auto; color: var(--color-text-muted); font-family: var(--font-mono); font-size: 11px; }
</style>
