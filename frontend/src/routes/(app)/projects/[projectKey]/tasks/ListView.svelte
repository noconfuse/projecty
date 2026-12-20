<script lang="ts">
  import type { Snippet } from 'svelte';
  import { page } from '$app/state';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import Avatar from '$lib/components/Avatar.svelte';
  import PriorityPill from '$lib/components/PriorityPill.svelte';
  import TaskTypePill from '$lib/components/TaskTypePill.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import LabelPill from '$lib/components/LabelPill.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listProjectMembers, listStatuses } from '$lib/api/projects';
  import { listMilestones } from '$lib/api/milestones';
  import { listPeriods } from '$lib/api/periods';
  import { copyTask, deleteTask, listAllProjectTasks, listLabels, listProjectDependencies, listTasks } from '$lib/api/tasks';
  import type { TaskFilters } from '$lib/api/tasks';
  import type { LabelView, Milestone, Period, ProjectMember, ProjectStatus, TaskView } from '$lib/api/types';
  import DependencyBadge, { buildDependencyRefs, type DependencyRefs } from '$lib/components/DependencyBadge.svelte';
  import TaskCreateModal from '$lib/features/task-create/TaskCreateModal.svelte';
  import TaskPageHead from './TaskPageHead.svelte';
  import { chainGuide } from '$lib/features/task-create/chain-guide.svelte';
  import { activeMembers, canDeleteTask, canWriteTask } from '$lib/features/task-permissions';
  import { computeTaskStats } from '$lib/features/task-stats';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { taskTypeOptions } from '$lib/features/task-types';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';

  interface Props {
    projectKey: string;
    /** 视图切换分段控件,由 tasks 外壳提供,渲染在页头 meta 行首位。 */
    viewSwitch: Snippet;
  }

  let { projectKey, viewSwitch }: Props = $props();

  let tasks = $state<TaskView[]>([]);
  let fullTasks = $state<TaskView[]>([]);
  let rootTasks = $state<TaskView[]>([]);
  let statuses = $state<ProjectStatus[]>([]);
  let members = $state<ProjectMember[]>([]);
  let labels = $state<LabelView[]>([]);
  let milestones = $state<Milestone[]>([]);
  let periods = $state<Period[]>([]);
  let currentPage = $state(1);
  let hasMore = $state(false);
  let total = $state(0);
  let loading = $state(true);
  let createOpen = $state(false);
  // 阶段链新手引导：气泡点「开始」后由当前视图打开新建任务弹窗，直进阶段链表单。
  let guideMode = $state(false);
  $effect(() => {
    if (chainGuide.consumeLaunch()) {
      guideMode = true;
      createOpen = true;
    }
  });
  let moreFiltersOpen = $state(false);
  let statusFilter = $state('');
  let parentFilter = $state('');
  let taskTypeFilter = $state('');
  let keywordFilter = $state('');
  // 搜索框按回车才提交,「已生效的关键词」单独存一份(理由同全局任务页:chip 不能撒谎)。
  let appliedKeyword = $state('');
  let assigneeFilter = $state('');
  let priorityFilter = $state('');
  let milestoneFilter = $state('');
  let labelFilter = $state('');
  let periodFilter = $state('');
  let hideDone = $state(false);
  let overdueFilter = $state(false);
  let dueSoonFilter = $state(false);
  // 阻塞三选一(''=全部):「仅看被阻塞/仅看可推进」是定位语义,走服务端筛选(分页下客户端过滤会漏其他页)。
  let blockedFilter = $state<'' | 'blocked' | 'unblocked'>('');
  // 依赖 hover 清单索引;计数由 TaskView 自带,边表只为清单服务。
  let depRefs = $state<DependencyRefs>({ blockedBy: new Map(), blocks: new Map() });
  let deletingId = $state<string | null>(null);
  // 复制中:置灰该行的 ⋮，防连点。
  let copyingKey = $state<string | null>(null);

  // 周期页「查看任务」跳入:URL period_id 即周期筛选。此 effect 先于 bindReload 的重载,
  // 保证同路由 search 变化时先同步筛选再拉数据;带参进入时展开「更多筛选」避免藏条件。
  $effect(() => {
    void page.url.search;
    const fromUrl = page.url.searchParams.get('period_id') ?? '';
    if (fromUrl !== periodFilter) {
      periodFilter = fromUrl;
      if (fromUrl) moreFiltersOpen = true;
    }
  });

  // 导出要带当前筛选 —— 页头提到四视图共享后，筛选条件由这里传进去。
  // 看板/时间线/日历没有筛选栏，那边不传即导出项目全部任务。
  const currentFilters = $derived<TaskFilters>({
    statusId: statusFilter || undefined,
    parentTaskId: parentFilter || undefined,
    taskType: taskTypeFilter || undefined,
    keyword: appliedKeyword.trim() || undefined,
    assigneeId: assigneeFilter && assigneeFilter !== 'none' ? assigneeFilter : undefined,
    unassigned: assigneeFilter === 'none',
    priority: priorityFilter || undefined,
    milestoneId: milestoneFilter || undefined,
    labelId: labelFilter || undefined,
    periodId: periodFilter || undefined,
    overdue: overdueFilter,
    dueSoon: dueSoonFilter,
    blocked: blockedFilter === '' ? undefined : blockedFilter === 'blocked'
  });

  const statusName = (id: string) => statuses.find((status) => status.id === id)?.name || id.slice(0, 8);
  const statusCategory = (id: string) => statuses.find((status) => status.id === id)?.category;
  const memberName = (id: string) => members.find((member) => member.user_id === id)?.display_name ?? id.slice(0, 8);
  const milestoneName = (id: string) => milestones.find((milestone) => milestone.id === id)?.name ?? id.slice(0, 8);
  const periodName = (id: string) => periods.find((period) => period.id === id)?.name ?? id.slice(0, 8);
  const labelName = (id: string) => labels.find((label) => label.id === id)?.name ?? id.slice(0, 8);
  const rootTaskLabel = (id: string) => {
    const root = rootTasks.find((task) => task.id === id);
    return root ? root.task_key : id.slice(0, 8);
  };
  const priorityName: Record<string, string> = { urgent: '紧急', high: '高', medium: '中', low: '低', none: '无' };
  const priorityOptions = Object.entries(priorityName).map(([value, label]) => ({ value, label }));
  // 自定义 Dropdown 选项:首项空值即「全部」,选中态触发框浅色弱化(同原生 select 占位项)。
  const statusFilterOptions = $derived([{ value: '', label: '全部状态' }, ...statuses.map((status) => ({ value: status.id, label: status.name }))]);
  const assigneeFilterOptions = $derived([
    { value: '', label: '全部负责人' },
    { value: 'none', label: '未分配' },
    // ⚠️ 用 activeMembers：筛选项里不该出现已被移出项目的人（同 MemberPicker）。
    ...activeMembers(members).map((member) => ({ value: member.user_id, label: member.display_name }))
  ]);
  const typeFilterOptions = [{ value: '', label: '全部类型' }, ...taskTypeOptions];
  const milestoneFilterOptions = $derived([{ value: '', label: '全部里程碑' }, ...milestones.map((milestone) => ({ value: milestone.id, label: milestone.name }))]);
  const periodFilterOptions = $derived([
    { value: '', label: '全部周期' },
    ...periods.map((period) => ({
      value: period.id,
      label: `${period.name}${period.status === 'active' ? '（开启中）' : period.status === 'closed' ? '（已关闭）' : ''}`
    }))
  ]);
  const labelFilterOptions = $derived([{ value: '', label: '全部标签' }, ...labels.map((label) => ({ value: label.id, label: label.name }))]);
  // category 存父任务标题,供选项副行展示与搜索匹配。
  const parentFilterOptions = $derived([{ value: '', label: '全部父任务' }, ...rootTasks.map((task) => ({ value: task.id, label: task.task_key, category: task.title }))]);
  const taskTypeLabel = (value: string) => taskTypeOptions.find((option) => option.value === value)?.label ?? value;
  // 父任务 Key 反查:优先当前页,再从全量根任务补齐,子任务行据此展示归属。
  const allTasks = $derived([...tasks, ...rootTasks]);
  const parentKeyOf = (task: TaskView) =>
    task.parent_task_id ? (allTasks.find((item) => item.id === task.parent_task_id)?.task_key ?? null) : null;
  const isOverdue = (task: TaskView) => Boolean(task.due_at && statusCategory(task.status_id) !== 'done' && new Date(task.due_at) < new Date());
  // 已完成任务折叠:纯客户端过滤,不打断服务端分页与筛选。
  const visibleTasks = $derived(hideDone ? tasks.filter((task) => statusCategory(task.status_id) !== 'done') : tasks);

  // 到期三选一(互斥)用一个下拉表达。原先只有「仅看逾期」一个开关,现在补上后端
  // 早已支持的 due_soon(7 天内到期)—— 与「状态/负责人/优先级」同一种控件语言。
  const dueFilterOptions = [
    { value: '', label: '全部到期' },
    { value: 'overdue', label: '仅看逾期' },
    { value: 'due_soon', label: '7 天内到期' }
  ];
  // 阻塞三选一:与到期筛选同一个控件语言(单下拉互斥)。首项用「全部任务」——
  // 「全部」与「全部到期」并存有歧义,「全部阻塞」又会被误读成「全被阻塞」。
  const blockedFilterOptions = [
    { value: '', label: '全部任务' },
    { value: 'blocked', label: '仅看被阻塞' },
    { value: 'unblocked', label: '仅看可推进' }
  ];
  const dueFilterValue = $derived(overdueFilter ? 'overdue' : dueSoonFilter ? 'due_soon' : '');

  function setDueFilter(next: 'none' | 'overdue' | 'due_soon') {
    const nextOverdue = next === 'overdue';
    const nextDueSoon = next === 'due_soon';
    if (nextOverdue === overdueFilter && nextDueSoon === dueSoonFilter) return;
    overdueFilter = nextOverdue;
    dueSoonFilter = nextDueSoon;
    applyFilters();
  }

  // 「更多筛选」面板里生效的条件数:用它替代原先「有筛选就把面板常开」的做法 ——
  // 常开既占地方,又会在用户刚收起面板时把它强行弹回来。
  const moreActiveCount = $derived([taskTypeFilter, milestoneFilter, periodFilter, labelFilter, parentFilter].filter(Boolean).length);

  // 生效筛选以 chips 回显,单项 × 取消。chip 一律基于「已提交」的关键词 ——
  // 搜索框要按回车才生效,直接用 keywordFilter 会边打字边冒 chip 而列表还没筛。
  const activeChips = $derived.by(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (appliedKeyword) chips.push({ key: 'kw', label: `关键词:${appliedKeyword}`, clear: () => { keywordFilter = ''; appliedKeyword = ''; applyFilters(); } });
    if (statusFilter) chips.push({ key: 'status', label: `状态:${statusName(statusFilter)}`, clear: () => { statusFilter = ''; applyFilters(); } });
    if (assigneeFilter) chips.push({ key: 'assignee', label: assigneeFilter === 'none' ? '负责人:未分配' : `负责人:${memberName(assigneeFilter)}`, clear: () => { assigneeFilter = ''; applyFilters(); } });
    if (priorityFilter) chips.push({ key: 'priority', label: `优先级:${priorityName[priorityFilter] ?? priorityFilter}`, clear: () => { priorityFilter = ''; applyFilters(); } });
    if (overdueFilter) chips.push({ key: 'due', label: '到期:仅看逾期', clear: () => { overdueFilter = false; applyFilters(); } });
    if (dueSoonFilter) chips.push({ key: 'due_soon', label: '到期:7 天内到期', clear: () => { dueSoonFilter = false; applyFilters(); } });
    if (blockedFilter) chips.push({ key: 'blocked', label: blockedFilter === 'blocked' ? '被阻塞' : '可推进', clear: () => { blockedFilter = ''; applyFilters(); } });
    if (taskTypeFilter) chips.push({ key: 'type', label: `类型:${taskTypeLabel(taskTypeFilter)}`, clear: () => { taskTypeFilter = ''; applyFilters(); } });
    if (milestoneFilter) chips.push({ key: 'milestone', label: `里程碑:${milestoneName(milestoneFilter)}`, clear: () => { milestoneFilter = ''; applyFilters(); } });
    if (periodFilter) chips.push({ key: 'period', label: `周期:${periodName(periodFilter)}`, clear: () => { periodFilter = ''; applyFilters(); } });
    if (labelFilter) chips.push({ key: 'label', label: `标签:${labelName(labelFilter)}`, clear: () => { labelFilter = ''; applyFilters(); } });
    if (parentFilter) chips.push({ key: 'parent', label: `父任务:${rootTaskLabel(parentFilter)}`, clear: () => { parentFilter = ''; applyFilters(); } });
    // hideDone 是纯客户端折叠开关, 不进 chips 行, 只在筛选行上显示 pressed 状态
    return chips;
  });

  // 有没有生效的筛选:决定「重置」是否可点。hideDone 不进 chips,所以要单独算上。
  const hasFilters = $derived(activeChips.length > 0 || hideDone);

  async function load(targetPage = 1) {
    loading = true;
    try {
      const [taskResponse, statusResponse, rootResponse, memberResponse, labelResponse, milestoneResponse, periodResponse, depResponse] = await Promise.all([
        listTasks(projectKey, targetPage, 20, {
          statusId: statusFilter || undefined,
          parentTaskId: parentFilter || undefined,
          taskType: taskTypeFilter || undefined,
          keyword: appliedKeyword.trim() || undefined,
          assigneeId: assigneeFilter && assigneeFilter !== 'none' ? assigneeFilter : undefined,
          unassigned: assigneeFilter === 'none',
          priority: priorityFilter || undefined,
          milestoneId: milestoneFilter || undefined,
          labelId: labelFilter || undefined,
          periodId: periodFilter || undefined,
          overdue: overdueFilter,
          dueSoon: dueSoonFilter,
          blocked: blockedFilter === '' ? undefined : blockedFilter === 'blocked'
        }),
        listStatuses(projectKey),
        // 后端 parent_task_id 只收 UUID,没有「仅根任务」参数,这里拉齐全部任务后客户端筛。
        // ⚠️ 以前是 `listTasks(projectKey, 1, 100)` —— 那句注释写的「全量拉一页」本身就是矛盾的:
        //   它只是**第 1 页**,任务超过 100 个时父任务下拉会**静默缺项**。
        listAllProjectTasks(projectKey),
        listProjectMembers(projectKey),
        listLabels(projectKey),
        listMilestones(projectKey),
        listPeriods(projectKey),
        // 项目级依赖边表:只为徽标 hover 清单服务(计数由 TaskView 自带)。
        listProjectDependencies(projectKey)
      ]);
      tasks = taskResponse.data.items;
      total = taskResponse.data.total;
      currentPage = taskResponse.data.page;
      hasMore = taskResponse.data.has_more;
      statuses = statusResponse.data;
      fullTasks = rootResponse;
      rootTasks = fullTasks.filter((task) => !task.parent_task_id);
      members = memberResponse.data.items;
      labels = labelResponse.data;
      milestones = milestoneResponse.data.items;
      periods = periodResponse.data.items;
      depRefs = buildDependencyRefs(depResponse.data.items);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务加载失败');
    } finally {
      loading = false;
    }
  }

  function applyFilters() {
    void load(1);
  }

  // 搜索框提交:先记下「已生效的关键词」再拉数据,chip 与列表才一致。
  function applySearch(event: SubmitEvent) {
    event.preventDefault();
    appliedKeyword = keywordFilter.trim();
    applyFilters();
  }

  function clearFilters() {
    statusFilter = '';
    parentFilter = '';
    taskTypeFilter = '';
    keywordFilter = '';
    appliedKeyword = '';
    assigneeFilter = '';
    priorityFilter = '';
    milestoneFilter = '';
    labelFilter = '';
    periodFilter = '';
    overdueFilter = false;
    dueSoonFilter = false;
    blockedFilter = '';
    hideDone = false;
    void load(1);
  }

  // 删除权限与后端一致:仅项目管理员(含超管)或任务创建人,其他成员不显示删除入口。
  const canDelete = (task: TaskView) => canDeleteTask(meStore.current, members, task);

  async function removeTask(task: TaskView) {
    if (
      !(await confirmDialog({
        title: '删除任务',
        message: `确定删除 ${task.task_key}「${task.title}」吗？删除后可在回收站恢复。`,
        confirmLabel: '删除',
        danger: true
      }))
    ) {
      return;
    }
    deletingId = task.id;
    try {
      await deleteTask(task.task_key, '用户从任务列表页删除任务');
      await load(currentPage);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务删除失败');
    } finally {
      deletingId = null;
    }
  }

  // 复制要求任务写权限(后端 copy_task → require_write_role,Member+);
  // 与「删除」的判据(Manager+ 或创建人)分开 —— 镜像 domain/permissions.rs 的 require_task_write。
  const canWrite = $derived(canWriteTask(meStore.current, members));

  // 复制任务:后端复制字段与标签,评论/附件/依赖不随行。
  // ⚠️ 与详情页不同 —— 这里**不跳转**,而是按本仓「新建后回第 1 页重拉」的约定刷新列表,
  //    并把新编号 toast 出来(否则在列表里点完看不到任何反馈)。
  async function duplicateTask(task: TaskView) {
    if (copyingKey) return;
    copyingKey = task.task_key;
    try {
      const created = (await copyTask(task.task_key)).data;
      toast.success(`已复制为 ${created.task_key}`);
      await load(1);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务复制失败');
    } finally {
      copyingKey = null;
    }
  }

  // 页头统计与其他视图同口径:基于全量(未过滤、未分页)任务,筛选只影响下方列表。
  const stats = $derived(computeTaskStats(fullTasks, statuses));

  bindReload(() => void load());
</script>

<TaskPageHead
  {projectKey}
  {stats}
  {viewSwitch}
  exportFilters={currentFilters}
  oncreate={() => (createOpen = true)}
  onchanged={() => void load(1)}
/>

<!-- ⚠️ `{#key}` 必留：弹窗的 `loaded` 只在**首次打开**拉一次下拉，而本视图在 `[projectKey]`
     路由下会被 SvelteKit 复用 ⇒ 换项目不重建就会拿到上一个项目的周期 / 成员。 -->
{#key projectKey}
  <TaskCreateModal
    {projectKey}
    open={createOpen}
    initialMode={guideMode ? 'chain' : undefined}
    onClose={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); }}
    onCreated={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); void load(1); }}
  />
{/key}

<div class="filter-bar">
  <form class="filter-search" onsubmit={applySearch}>
    <input class="field" bind:value={keywordFilter} placeholder="搜索标题或编号" aria-label="按关键词筛选" />
  </form>
  <Dropdown
    value={statusFilter}
    options={statusFilterOptions}
    placeholder="状态"
    ariaLabel="按状态筛选"
    class="boxed"
    onselect={(value) => { statusFilter = value; applyFilters(); }}
  />
  <Dropdown
    value={assigneeFilter}
    options={assigneeFilterOptions}
    placeholder="负责人"
    ariaLabel="按负责人筛选"
    class="boxed"
    onselect={(value) => { assigneeFilter = value; applyFilters(); }}
  />
  <Dropdown
    value={priorityFilter}
    options={[{ value: '', label: '全部优先级' }, ...priorityOptions]}
    placeholder="优先级"
    ariaLabel="按优先级筛选"
    class="boxed"
    onselect={(value) => { priorityFilter = value; applyFilters(); }}
  />
  <Dropdown
    value={dueFilterValue}
    options={dueFilterOptions}
    placeholder="到期"
    ariaLabel="按到期时间筛选"
    class="boxed"
    onselect={(value) => setDueFilter(value === 'overdue' ? 'overdue' : value === 'due_soon' ? 'due_soon' : 'none')}
  />
  <Dropdown
    value={blockedFilter}
    options={blockedFilterOptions}
    placeholder="阻塞"
    ariaLabel="按阻塞状态筛选"
    class="boxed"
    onselect={(value) => { blockedFilter = value as '' | 'blocked' | 'unblocked'; applyFilters(); }}
  />
  <!-- 独立开关(可同时开)的 on 态用 .filter-toggle,与 chips 里回显已生效筛选的 .filter-tag 同色。
       两个 class: 必须互斥(btn-muted 在 components.css 里更靠后,叠加会盖掉文字色)。 -->
  <button class="btn" class:btn-muted={!hideDone} class:filter-toggle={hideDone} type="button" onclick={() => (hideDone = !hideDone)}>
    隐藏已完成
  </button>
  <!-- 「更多筛选」是**面板开关**,不是筛选条件:所以它不用 .filter-toggle(那会读成
       「有个筛选生效了」),而是在按钮上带出面板内生效的条件数,避免条件被藏起来看不见。 -->
  <button class="btn btn-secondary" type="button" aria-expanded={moreFiltersOpen} onclick={() => (moreFiltersOpen = !moreFiltersOpen)}>
    {moreFiltersOpen ? '收起筛选' : '更多筛选'}{#if moreActiveCount}<span class="more-count">{moreActiveCount}</span>{/if}
  </button>
  <button class="btn btn-secondary filter-reset" type="button" onclick={clearFilters} disabled={loading || !hasFilters}>重置</button>
</div>
{#if moreFiltersOpen}
  <div class="filter-bar-more">
    <Dropdown
      value={taskTypeFilter}
      options={typeFilterOptions}
      placeholder="类型"
      ariaLabel="按类型筛选"
      class="boxed"
      onselect={(value) => { taskTypeFilter = value; applyFilters(); }}
    />
    <Dropdown
      value={milestoneFilter}
      options={milestoneFilterOptions}
      placeholder="里程碑"
      ariaLabel="按里程碑筛选"
      class="boxed"
      onselect={(value) => { milestoneFilter = value; applyFilters(); }}
    />
    <Dropdown
      value={periodFilter}
      options={periodFilterOptions}
      placeholder="周期"
      ariaLabel="按周期筛选"
      class="boxed"
      onselect={(value) => { periodFilter = value; applyFilters(); }}
    />
    <Dropdown
      value={labelFilter}
      options={labelFilterOptions}
      placeholder="标签"
      ariaLabel="按标签筛选"
      class="boxed"
      onselect={(value) => { labelFilter = value; applyFilters(); }}
    />
    <Dropdown
      value={parentFilter}
      options={parentFilterOptions}
      placeholder="父任务"
      ariaLabel="按父任务筛选"
      class="boxed"
      searchable
      filter={(option, keyword) => (option.label ?? '').toLowerCase().includes(keyword) || (option.category ?? '').toLowerCase().includes(keyword)}
      onselect={(value) => { parentFilter = value; applyFilters(); }}
    >
      {#snippet option({ option: item })}
        <span class="dd-opt-main">{item.label}</span>
        {#if item.category}<span class="dd-opt-sub">{item.category}</span>{/if}
      {/snippet}
    </Dropdown>
  </div>
{/if}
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
{:else if !visibleTasks.length}
  {#if hasFilters}
    <EmptyState icon="search" title="没有匹配的任务" actionLabel="重置筛选" onAction={clearFilters} />
  {:else}
    <EmptyState icon="clipboard" title="还没有任务" actionLabel="新建任务" onAction={() => (createOpen = true)} />
  {/if}
{:else}
  <section class="list-panel">
    <div class="table-head" role="row">
      <span>编号</span><span>标题</span><span>状态</span><span>负责人</span><span>优先级</span><span>截止</span><span></span>
    </div>
    {#each visibleTasks as task (task.id)}
      <div class="task-row" class:subtask={task.parent_task_id}>
        <a class="task-key" href={`/tasks/${task.task_key}`} title={parentKeyOf(task) ? `父任务 ${parentKeyOf(task)}` : task.task_key}>
          {#if task.parent_task_id}↳ {/if}{task.task_key}
        </a>
        <a class="task-title" href={`/tasks/${task.task_key}`}>
          <span class="title-text">{task.title}</span>
          {#if !task.parent_task_id && task.subtask_total}
            <span class="subtask-progress">{task.subtask_done}/{task.subtask_total}</span>
          {/if}
          <DependencyBadge
            blockedByCount={task.blocked_by_open_count}
            blocksCount={task.blocks_open_count}
            blockedByList={depRefs.blockedBy.get(task.task_key) ?? []}
            blocksList={depRefs.blocks.get(task.task_key) ?? []}
          />
          {#if task.labels.length}
            <span class="title-labels">
              {#each task.labels.slice(0, 2) as label (label.id)}
                <LabelPill name={label.name} />
              {/each}
            </span>
          {/if}
          {#if task.periods.length || task.milestone_name}
            <span class="title-meta">
              {#each task.periods.slice(0, 1) as period (period.id)}
                <span class="lm-pill period-pill">{period.name}</span>
              {/each}
              {#if task.milestone_name}
                <span class="lm-pill milestone-pill"><Icon name="flag" size={12} /> {task.milestone_name}</span>
              {/if}
            </span>
          {/if}
        </a>
        <span class="cell-status"><StatusBadge name={statusName(task.status_id)} category={statusCategory(task.status_id)} /></span>
        <span class="cell-assignee">
          {#if task.assignee_name}<Avatar name={task.assignee_name} size={18} />{task.assignee_name}{:else}<span class="unassigned">未分配</span>{/if}
        </span>
        <span class="cell-priority"><PriorityPill priority={task.priority} /></span>
        <span class="cell-due" class:danger={isOverdue(task)}>
          {#if task.due_at}{new Date(task.due_at).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' })}{:else}—{/if}
        </span>
        {#if canWrite || canDelete(task)}
          <span class="row-actions">
            <ActionMenu
              actions={[
                { value: 'duplicate', label: '复制' },
                ...(canDelete(task) ? [{ value: 'delete', label: '删除', danger: true }] : [])
              ]}
              ariaLabel={`任务 ${task.task_key} 的操作`}
              panelWidth={130}
              disabled={deletingId === task.id || copyingKey === task.task_key}
              onselect={(action) => {
                if (action === 'duplicate') void duplicateTask(task);
                else if (action === 'delete') void removeTask(task);
              }}
            />
          </span>
        {/if}
      </div>
    {/each}
  </section>

  <Pager page={currentPage} hasMore={hasMore} {loading} onpage={(p) => void load(p)} />
{/if}

<style>
  /* 页头(.page-head / .header-actions / .meta-row)连同它的模态已搬进 TaskPageHead.svelte,
     .pager 在 components.css —— 这里不再需要它们的选择器(留着就是死样式)。 */

  /* .filter-bar / .filter-search / .filter-reset / .filter-bar-more / .filter-chips /
     .filter-count / .filter-tag / .filter-total / .filter-toggle 已统一在 components.css */
  /* 「更多筛选」按钮上的条件数徽标:提示面板里还藏着几个生效的条件 */
  .more-count { display: inline-grid; place-items: center; min-width: 16px; height: 16px; padding: 0 4px; border-radius: 999px; background: var(--color-primary-soft); color: var(--color-primary-strong); font-size: 11px; font-weight: 500; }
  /* 父任务筛选选项:编号 + 浅色标题副行 */
  .dd-opt-main { flex: none; font-family: var(--font-mono); font-size: 12px; }
  .dd-opt-sub { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text-muted); font-size: 12px; }

  /* .pager 已统一在 components.css */

  .list-panel { background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); overflow: hidden; }
  .table-head, .task-row {
    display: grid;
    grid-template-columns: 130px minmax(0, 1fr) 110px 130px 64px 64px 44px;
    gap: 12px;
    align-items: center;
    padding: 9px 14px;
  }
  .table-head { font-size: 12px; color: var(--color-text-muted); border-bottom: 1px solid var(--color-border); }
  /* 表头对齐与单元格内容一致:优先级居中,截止列右对齐。 */
  .table-head span:nth-child(5) { text-align: center; }
  .table-head span:nth-child(6), .table-head span:last-child { text-align: right; }
  .task-row { font-size: 13px; color: var(--color-text); border-top: 1px solid var(--color-border-weak); transition: background-color var(--transition-fast); }
  .task-row:first-of-type { border-top: 0; }
  .task-row:hover { background: var(--color-hover); }
  .task-row.subtask { padding-left: 30px; }
  .task-key { color: var(--color-text-muted); font-family: var(--font-mono); font-size: 12px; text-decoration: none; white-space: nowrap; }
  .task-row:hover .task-key { color: var(--color-primary-strong); }
  .task-title { min-width: 0; display: flex; align-items: center; gap: 8px; color: var(--color-text); text-decoration: none; font-weight: 500; }
  .title-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .task-row:hover .task-title { color: var(--color-primary); }
  .subtask-progress { flex: none; padding: 1px 7px; border-radius: 999px; background: var(--color-hover); color: var(--color-text-muted); font-family: var(--font-mono); font-size: 11px; }
  .title-labels { display: inline-flex; gap: 4px; flex: none; }
  .title-meta { display: inline-flex; gap: 4px; flex: none; }
  .lm-pill { font-size: 11px; padding: 1px 7px; border-radius: 999px; line-height: 1.6; }
  .lm-pill.period-pill { background: color-mix(in srgb, var(--color-primary) 16%, transparent); color: var(--color-primary); }
  .lm-pill.milestone-pill { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  /* chip 是 inline-flex,作为 grid 直接子项会被 stretch 撑满列宽,需包一层单元格容器。 */
  .cell-status { display: inline-flex; min-width: 0; }
  .cell-assignee { display: inline-flex; align-items: center; gap: 6px; color: var(--color-text-muted); font-size: 12px; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .unassigned { color: var(--color-text-muted); font-size: 12px; }
  .cell-priority { display: inline-flex; justify-content: center; }
  .cell-due { text-align: right; font-size: 12px; color: var(--color-text-muted); font-family: var(--font-mono); }
  .cell-due.danger { color: var(--color-danger); font-weight: 500; }
  /* 行内操作收进 ⋮ 菜单(与任务详情页同一个 ActionMenu) —— 悬停才显形,但不再是隐形红字。
     focus-within 兜住键盘用户:Tab 进菜单时同样显现。 */
  .row-actions { justify-self: end; display: inline-flex; opacity: 0; transition: opacity var(--transition-fast); }
  .task-row:hover .row-actions, .row-actions:focus-within { opacity: 1; }

  /* 导入的样式随模态一起搬进 TaskPageHead.svelte */

  @media (max-width: 900px) {
    .table-head { display: none; }
    .task-row { grid-template-columns: minmax(0, 1fr) auto; row-gap: 6px; }
    .task-key, .cell-priority, .cell-due, .row-actions { display: none; }
  }
</style>
