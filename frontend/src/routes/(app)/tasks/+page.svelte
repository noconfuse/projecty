<script lang="ts">
  import Avatar from '$lib/components/Avatar.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import PriorityPill from '$lib/components/PriorityPill.svelte';
  import TaskTypePill from '$lib/components/TaskTypePill.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import DependencyBadge, { buildDependencyRefs, type DependencyRefs } from '$lib/components/DependencyBadge.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listMyTasks, listProjectDependencies } from '$lib/api/tasks';
  import type { TaskListItem } from '$lib/api/types';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { page as appPage } from '$app/state';

  type Scope = 'assignee' | 'reporter' | 'reviewer' | 'all';

  const scopes: { value: Scope; label: string }[] = [
    { value: 'assignee', label: '我负责的' },
    { value: 'reporter', label: '我创建的' },
    { value: 'reviewer', label: '我评审的' },
    { value: 'all', label: '全部' }
  ];
  const scopeLabel: Record<Scope, string> = {
    assignee: '我负责的',
    reporter: '我创建的',
    reviewer: '我评审的',
    all: '可见项目全部'
  };

  // 初始化读 URL 参数:工作台「关注」面板等入口可带参直达(?scope=&overdue=1&due_soon=1&keyword=)。
  function initialScope(value: string | null): Scope {
    return value === 'reporter' || value === 'all' || value === 'reviewer' ? value : 'assignee';
  }

  let scope = $state<Scope>(initialScope(appPage.url.searchParams.get('scope')));
  let keyword = $state(appPage.url.searchParams.get('keyword') ?? '');
  // 搜索框按回车才提交,所以「已生效的关键词」单独存一份 —— 否则边打字边冒出
  // 「关键词:xxx」的 chip,列表却还没筛,chip 在撒谎。
  let appliedKeyword = $state(appPage.url.searchParams.get('keyword') ?? '');
  let overdueOnly = $state(appPage.url.searchParams.get('overdue') === '1');
  let dueSoonOnly = $state(appPage.url.searchParams.get('due_soon') === '1');
  let blockedFilter = $state<'' | 'blocked' | 'unblocked'>('');
  let depRefs = $state<DependencyRefs>({ blockedBy: new Map(), blocks: new Map() });
  let items = $state<TaskListItem[]>([]);
  let total = $state(0);
  let page = $state(1);
  let hasMore = $state(false);
  let loading = $state(true);
  let appending = $state(false);

  const isOverdue = (task: TaskListItem) => Boolean(task.due_at && task.status_category !== 'done' && new Date(task.due_at) < new Date());

  const groups = $derived.by(() => {
    const map = new Map<string, { projectKey: string; projectName: string; tasks: TaskListItem[] }>();
    for (const item of items) {
      const group = map.get(item.project_key) ?? {
        projectKey: item.project_key,
        projectName: item.project_name || item.project_key,
        tasks: []
      };
      group.tasks.push(item);
      map.set(item.project_key, group);
    }
    return [...map.values()];
  });

  // 到期三选一(互斥)用一个下拉表达:与项目「任务」tab 的筛选行同一种控件语言。
  const dueFilterOptions = [
    { value: '', label: '全部到期' },
    { value: 'overdue', label: '仅看逾期' },
    { value: 'due_soon', label: '7 天内到期' }
  ];
  const dueFilter = $derived(overdueOnly ? 'overdue' : dueSoonOnly ? 'due_soon' : '');

  // 阻塞三选一:与项目「任务」tab 的 blocked 筛选同口径(存在未完成前置 = 被阻塞)。
  const blockedFilterOptions = [
    { value: '', label: '全部任务' },
    { value: 'blocked', label: '仅看被阻塞' },
    { value: 'unblocked', label: '仅看可推进' }
  ];

  // 已生效的筛选回显:chip 一律基于「已提交」的值(关键词要按回车才生效),可单点 × 取消。
  const activeChips = $derived.by(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (appliedKeyword) chips.push({ key: 'kw', label: `关键词:${appliedKeyword}`, clear: () => { keyword = ''; appliedKeyword = ''; items = []; void load(1); } });
    if (overdueOnly) chips.push({ key: 'due', label: '到期:仅看逾期', clear: () => { overdueOnly = false; items = []; void load(1); } });
    if (dueSoonOnly) chips.push({ key: 'due_soon', label: '到期:7 天内到期', clear: () => { dueSoonOnly = false; items = []; void load(1); } });
    if (blockedFilter) chips.push({ key: 'blocked', label: blockedFilter === 'blocked' ? '被阻塞' : '可推进', clear: () => { blockedFilter = ''; items = []; void load(1); } });
    return chips;
  });

  async function load(targetPage = 1, append = false) {
    if (append) appending = true;
    else {
      loading = true;
    }
    try {
      const response = await listMyTasks(scope, targetPage, 30, {
        keyword: appliedKeyword.trim() || undefined,
        overdue: overdueOnly,
        dueSoon: dueSoonOnly,
        blocked: blockedFilter ? blockedFilter === 'blocked' : undefined
      });
      items = append ? [...items, ...response.data.items] : response.data.items;
      total = response.data.total;
      page = response.data.page;
      hasMore = response.data.has_more;
      // 跨项目页没有全量任务索引,hover 清单靠边表自给(边表带双端标题/完成状态)。
      // 边表拉取失败只影响 hover 清单,不影响列表本身,独立容错。
      try {
        const projectKeys = [...new Set(items.map((item) => item.project_key))];
        const edgeLists = await Promise.all(projectKeys.map((pk) => listProjectDependencies(pk)));
        depRefs = buildDependencyRefs(edgeLists.flatMap((res) => res.data.items));
      } catch {
        depRefs = { blockedBy: new Map(), blocks: new Map() };
      }
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务加载失败');
    } finally {
      loading = false;
      appending = false;
    }
  }

  function switchScope(next: Scope) {
    if (next === scope) return;
    scope = next;
    items = [];
    void load(1);
  }

  function applySearch(event: SubmitEvent) {
    event.preventDefault();
    appliedKeyword = keyword.trim();
    items = [];
    void load(1);
  }

  // 到期筛选三选一(互斥):点已选中的项不生效,回到「全部到期」点第一项。
  function setDueFilter(next: 'none' | 'overdue' | 'due_soon') {
    const nextOverdue = next === 'overdue';
    const nextDueSoon = next === 'due_soon';
    if (nextOverdue === overdueOnly && nextDueSoon === dueSoonOnly) return;
    overdueOnly = nextOverdue;
    dueSoonOnly = nextDueSoon;
    items = [];
    void load(1);
  }

  // 阻塞筛选三选一:点已选中的项不生效,回到「全部任务」点第一项。
  function setBlockedFilter(next: string) {
    const value = next === 'blocked' || next === 'unblocked' ? next : '';
    if (value === blockedFilter) return;
    blockedFilter = value;
    items = [];
    void load(1);
  }

  function resetFilters() {
    keyword = '';
    appliedKeyword = '';
    overdueOnly = false;
    dueSoonOnly = false;
    blockedFilter = '';
    items = [];
    void load(1);
  }

  bindReload(() => void load(1));
</script>

<!-- 范围(我负责的/…)是「N 选 1 的模式切换」,放页头 meta 行;筛选行里只留筛选控件。
     .segmented 实测 30px,和 .field / .dd-trigger / .btn 的 36px 摆同一条水平线上高度一定不齐。 -->
<PageHeader title="任务">
  {#snippet meta()}
    <div class="segmented" role="tablist" aria-label="任务范围">
      {#each scopes as item}
        <button
          class:active={scope === item.value}
          role="tab"
          aria-selected={scope === item.value}
          type="button"
          title={scopeLabel[item.value]}
          onclick={() => switchScope(item.value)}
        >
          {item.label}
        </button>
      {/each}
    </div>
  {/snippet}
</PageHeader>

<div class="filter-bar">
  <form class="filter-search" onsubmit={applySearch}>
    <input class="field" bind:value={keyword} placeholder="搜索标题或编号" aria-label="搜索任务" />
  </form>
  <Dropdown
    class="boxed"
    value={dueFilter}
    options={dueFilterOptions}
    ariaLabel="按到期时间筛选"
    onselect={(value) => setDueFilter(value === 'overdue' ? 'overdue' : value === 'due_soon' ? 'due_soon' : 'none')}
  />
  <Dropdown
    class="boxed"
    value={blockedFilter}
    options={blockedFilterOptions}
    ariaLabel="按阻塞状态筛选"
    onselect={setBlockedFilter}
  />
  <button class="btn btn-secondary filter-reset" type="button" onclick={resetFilters} disabled={!activeChips.length}>重置</button>
</div>

<div class="filter-chips">
  {#if activeChips.length}
    <span class="filter-count">已选 {activeChips.length} 项</span>
    {#each activeChips as chip (chip.key)}
      <span class="filter-tag">
        {chip.label}
        <button type="button" aria-label={`取消筛选 ${chip.label}`} onclick={chip.clear}>×</button>
      </span>
    {/each}
  {/if}
  <span class="filter-total">共 {total} 条</span>
</div>

{#if loading}
  <LoadingState label="正在加载任务…" />
{:else if !groups.length}
  {#if activeChips.length}
    <EmptyState icon="search" title="没有匹配的任务" actionLabel="重置筛选" onAction={resetFilters} />
  {:else}
    <EmptyState icon="clipboard" title="没有任务" actionLabel="去项目列表" actionHref="/projects" />
  {/if}
{:else}
  <section class="list-panel">
    {#each groups as group (group.projectKey)}
      <div class="group-bar">
        <code>{group.projectKey}</code>
        <span>{group.projectName}</span>
        <span class="group-count">{group.tasks.length} 项</span>
      </div>
      {#each group.tasks as task (task.id)}
        <a class="task-row" href={`/tasks/${task.task_key}`}>
          <span class="task-key">{task.task_key}</span>
          <span class="task-title">
            <span class="title-text">{task.title}</span>
            <DependencyBadge
              blockedByCount={task.blocked_by_open_count}
              blocksCount={task.blocks_open_count}
              blockedByList={depRefs.blockedBy.get(task.task_key) ?? []}
              blocksList={depRefs.blocks.get(task.task_key) ?? []}
            />
          </span>
          <StatusBadge name={task.status_name} category={task.status_category} />
          <span class="col-type"><TaskTypePill taskType={task.task_type} /></span>
          <span class="col-priority"><PriorityPill priority={task.priority} /></span>
          <span class="col-assignee">
            {#if task.assignee_name}<Avatar name={task.assignee_name} size={18} />{:else}<span class="unassigned">未分配</span>{/if}
          </span>
          <span class="due" class:danger={isOverdue(task)}>
            {#if task.due_at}{new Date(task.due_at).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' })}{:else}—{/if}
          </span>
        </a>
      {/each}
    {/each}
  </section>
  {#if hasMore}
    <div class="pager center">
      <button class="btn btn-secondary btn-sm" type="button" disabled={appending} onclick={() => void load(page + 1, true)}>
        {appending ? '加载中…' : '加载更多'}
      </button>
    </div>
  {/if}
{/if}

<style>
  /* .filter-bar / .filter-search / .filter-reset / .filter-chips / .filter-count /
     .filter-tag / .filter-total / .segmented / .page-head / .meta-row / .sep / .pager
     已统一在 components.css —— 本页不再自造筛选栏样式。 */

  .list-panel { background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); overflow: hidden; }
  .group-bar { display: flex; align-items: center; gap: 8px; padding: 10px 14px 6px; font-size: 12px; color: var(--color-text-muted); }
  .group-bar code { color: var(--color-primary-strong); font-family: var(--font-mono); }
  .group-bar + .task-row { border-top: 1px solid var(--color-border-weak); }
  .group-count { margin-left: auto; font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }

  .task-row {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr) auto auto auto minmax(60px, auto) 56px;
    align-items: center;
    gap: 12px;
    padding: 10px 14px;
    color: var(--color-text);
    text-decoration: none;
    font-size: 13px;
    transition: background-color var(--transition-fast);
  }
  .task-row:hover { background: var(--color-hover); }
  .task-key { color: var(--color-text-muted); font-family: var(--font-mono); font-size: 12px; }
  .task-row:hover .task-key { color: var(--color-primary-strong); }
  .task-title { min-width: 0; display: flex; align-items: center; gap: 8px; font-weight: 500; }
  .title-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .col-type, .col-priority, .col-assignee { display: inline-flex; align-items: center; justify-content: center; }
  .col-assignee { color: var(--color-text-muted); }
  .unassigned { font-size: 12px; color: var(--color-text-muted); }
  .due { text-align: right; font-size: 12px; color: var(--color-text-muted); font-family: var(--font-mono); }
  .due.danger { color: var(--color-danger); font-weight: 500; }

  @media (max-width: 760px) {
    .task-row { grid-template-columns: minmax(0, 1fr) auto; row-gap: 6px; }
    .task-key, .col-type, .col-priority, .due { display: none; }
  }
</style>
