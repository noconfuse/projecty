<script lang="ts">
  import { onMount } from 'svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import CreateProjectModal from '$lib/components/CreateProjectModal.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listProjects } from '$lib/api/projects';
  import type { ProjectView } from '$lib/api/types';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';

  type ArchivedFilter = 'active' | 'archived' | 'all';
  let archivedFilter = $state<ArchivedFilter>('active');

  let projects = $state<ProjectView[]>([]);
  let page = $state(1);
  let total = $state(0);
  let hasMore = $state(false);
  let loading = $state(true);

  function openModal() { window.dispatchEvent(new CustomEvent('create-project:open')); }

  async function loadProjects(targetPage = page) {
    loading = true;
    try {
      const response = await listProjects(targetPage, 12, archivedFilter);
      projects = response.data.items;
      page = response.data.page;
      total = response.data.total;
      hasMore = response.data.has_more;
    }
    catch (error) { toast.error(error instanceof ApiClientError ? error.message : '项目加载失败'); }
    finally { loading = false; }
  }

  function onFilterChange(f: ArchivedFilter) {
    archivedFilter = f;
    void loadProjects(1);
  }

  onMount(() => { void loadProjects(); });
</script>

<PageHeader title="项目" description={`共 ${total} 项`}>
  {#snippet actions()}
    <div class="tabs">
      <button class="tab" class:active={archivedFilter === 'active'} onclick={() => onFilterChange('active')}>活跃</button>
      <button class="tab" class:active={archivedFilter === 'archived'} onclick={() => onFilterChange('archived')}>已归档</button>
      <button class="tab" class:active={archivedFilter === 'all'} onclick={() => onFilterChange('all')}>全部</button>
    </div>
    <button class="btn btn-primary btn-sm" type="button" onclick={openModal}>＋ 新建项目</button>
  {/snippet}
</PageHeader>

{#if loading}
  <LoadingState label="正在加载项目…" />
{:else if projects.length === 0}
  {#if archivedFilter === 'archived'}
    <EmptyState title="没有已归档的项目" icon="folder" />
  {:else if archivedFilter === 'all'}
    <EmptyState title="还没有任何项目" icon="folder" actionLabel="创建项目" onAction={openModal} />
  {:else if meStore.isAdmin}
    <EmptyState title="从第一个项目开始搭建" icon="folder" actionLabel="创建项目" onAction={openModal} />
  {:else}
    <EmptyState title="你还没有加入任何项目" icon="folder" actionLabel="创建项目" onAction={openModal} />
  {/if}
{:else}
  <div class="project-list">{#each projects as project}<a class="project-card" class:archived={project.archived_at} href={`/projects/${project.project_key}`}><div class="project-card-top"><strong>{project.project_key}</strong><span class="card-top-badges">{#if project.current_period}<span class="period-label">{project.current_period.name}</span>{/if}{#if project.archived_at}<span class="archived-label">已归档</span>{/if}</span></div><h3>{project.name}</h3><p>{project.description || '暂未填写项目描述'}</p><div class="project-meta"><span>任务编号 {project.task_number_seed}</span><span>更新于 {new Date(project.updated_at).toLocaleDateString('zh-CN')}</span></div></a>{/each}</div>
  <Pager page={page} hasMore={hasMore} {loading} onpage={(p) => void loadProjects(p)} />
{/if}

<CreateProjectModal />

<style>
  h3,p{margin:0}
  /* segmented tabs */
  .tabs{display:flex;gap:4px;padding:3px;background:var(--color-surface-sunken);border-radius:var(--radius-md)}
  .tabs .tab{padding:4px 12px;font-size:13px;font-weight:400;color:var(--color-text-muted);background:transparent;border:none;border-radius:calc(var(--radius-md) - 2px);cursor:pointer;transition:all var(--transition-fast)}
  .tabs .tab:hover{color:var(--color-text)}
  .tabs .tab.active{color:var(--color-text);background:var(--color-surface);box-shadow:0 1px 2px rgba(0,0,0,.06)}
  /* grid */
  .project-list{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:14px}
  .project-card{display:grid;gap:8px;min-width:0;padding:14px;border:1px solid var(--color-border);border-radius:var(--radius-md);background:var(--color-surface);color:var(--color-text);text-decoration:none;transition:border-color var(--transition-fast)}
  .project-card:hover{border-color:var(--color-border-strong)}
  /* 归档卡片降次级 */
  .project-card.archived{background:var(--color-surface-sunken);border-color:var(--color-border-weak);color:var(--color-text-muted)}
  .project-card.archived:hover{border-color:var(--color-border)}
  .project-card.archived strong{color:var(--color-text-muted)}
  .project-card.archived h3{color:var(--color-text-muted)}
  .project-card.archived p{opacity:.7}
  .project-card.archived .project-meta{opacity:.6}
  .project-card-top{display:flex;align-items:center;justify-content:space-between;gap:8px}
  .project-card-top strong{color:var(--color-primary-strong);font-family:var(--font-mono);font-size:13px}
  .project-card h3{font-size:14px;font-weight:500}
  .project-card p{color:var(--color-text-muted);font-size:13px;line-height:1.5}
  .project-meta{display:flex;justify-content:space-between;gap:8px;padding-top:8px;border-top:1px solid var(--color-border-weak);color:var(--color-text-muted);font-size:12px}
  .archived-label{padding:2px 7px;border-radius:999px;color:var(--color-warning);background:color-mix(in srgb,var(--color-warning) 14%,transparent);font-size:12px}
  .card-top-badges{display:flex;align-items:center;gap:6px;min-width:0}
  .period-label{max-width:140px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding:2px 7px;border-radius:999px;color:var(--status-active);background:color-mix(in srgb,var(--status-active) 12%,transparent);font-size:12px}
  @media(max-width:1100px){.project-list{grid-template-columns:repeat(2,minmax(0,1fr))}}
  @media(max-width:640px){.project-list{grid-template-columns:1fr}.project-meta{display:grid}.tabs{order:2;width:100%;justify-content:flex-start}}
</style>
