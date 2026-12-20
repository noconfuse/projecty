<script lang="ts">
  import { ApiClientError } from '$lib/api/client';
  import { listProjectMembers, listStatuses } from '$lib/api/projects';
  import { listMilestones } from '$lib/api/milestones';
  import { listPeriods } from '$lib/api/periods';
  import { copyTask, createTask, deleteTask, listAllProjectTasks, listProjectDependencies, moveTask } from '$lib/api/tasks';
  import { listHandovers, createHandover } from '$lib/api/handovers';
  import type { Milestone, Period, ProjectMember, ProjectStatus, TaskView } from '$lib/api/types';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { activeMembers, canDeleteTask, canWriteTask, isFlowExempt } from '$lib/features/task-permissions';
  import { computeTaskStats } from '$lib/features/task-stats';
  import { confirmDialog, handoffDialog, parseHandoffFailure } from '$lib/features/ui/dialog.svelte';
  import { askResolution } from '$lib/features/tasks/resolution';
  import { toast } from '$lib/features/ui/toast.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import { buildDependencyRefs, type DependencyRefs } from '$lib/components/DependencyBadge.svelte';
  import BoardColumn from './BoardColumn.svelte';

  interface Props {
    projectKey: string;
    /** 「查看全链」等入口带 ?label=<id> 进来时,由外层读 URL 传入,作为标签筛选初值(之后用户可改)。 */
    initialLabelId?: string;
  }

  let { projectKey, initialLabelId }: Props = $props();

  let statuses = $state<ProjectStatus[]>([]);
  let tasks = $state<TaskView[]>([]);
  let members = $state<ProjectMember[]>([]);
  let milestones = $state<Milestone[]>([]);
  let periods = $state<Period[]>([]);
  // 依赖 hover 清单索引;计数由 TaskView 自带,边表只为清单服务。
  let depRefs = $state<DependencyRefs>({ blockedBy: new Map(), blocks: new Map() });
  let loading = $state(true);
  let draggingId = $state<string | null>(null);
  // 落点以「插到哪张卡之前」表达:null = 插到列尾。被过滤隐藏的卡片不参与,
  // 位置换算始终基于完整列序,与后端重编号一致。
  let dropTarget = $state<{ statusId: string; beforeTaskId: string | null } | null>(null);
  let groupMode = $state<'none' | 'assignee' | 'label' | 'milestone'>('none');
  let keyword = $state('');
  let assigneeFilter = $state('');
  // svelte-ignore state_referenced_locally —— 预期只取初值:带进 ?label= 进来时预选,之后用户可改。
  let labelFilter = $state(initialLabelId ?? '');
  // 复制/删除进行中:置灰该卡片的 ⋮,防连点。
  let busyKey = $state<string | null>(null);
  // 幂等(docs/21):同一次提交重试复用同一个 client_request_id,成功后清空。
  let pendingQuickAddId = $state('');

  const groupOptions: { value: 'none' | 'assignee' | 'label' | 'milestone'; label: string }[] = [
    { value: 'none', label: '不分组' },
    { value: 'assignee', label: '按负责人' },
    { value: 'label', label: '按标签' },
    { value: 'milestone', label: '按里程碑' }
  ];

  // 筛选项首项为空值「全部」,选中态触发框以浅色弱化(同原生 select 的占位项)。
  const assigneeOptions = $derived([
    { value: '', label: '全部负责人' },
    { value: 'none', label: '未分配' },
    // ⚠️ 用 activeMembers：筛选项里不该出现已被移出项目的人（同 MemberPicker）。
    ...activeMembers(members).map((member) => ({ value: member.user_id, label: member.display_name }))
  ]);

  // 泳道分组:标签取首个,无值任务归「未分组」。
  const groupOf = $derived.by<((task: TaskView) => string) | null>(() => {
    switch (groupMode) {
      case 'assignee':
        return (task) => task.assignee_name ?? '未分配';
      case 'label':
        return (task) => task.labels[0]?.name ?? '未分组';
      case 'milestone':
        return (task) =>
          milestones.find((milestone) => milestone.id === task.milestone_id)?.name ?? '未关联里程碑';
      default:
        return null;
    }
  });

  // 客户端筛选:只作用于渲染,完整 tasks 保留用于落点换算与计数。
  const filtered = $derived.by(() => {
    const kw = keyword.trim().toLowerCase();
    return tasks.filter((task) => {
      if (kw && !task.title.toLowerCase().includes(kw) && !task.task_key.toLowerCase().includes(kw)) return false;
      if (assigneeFilter === 'none') {
        if (task.assignee_id) return false;
      } else if (assigneeFilter && task.assignee_id !== assigneeFilter) return false;
      if (labelFilter && !task.labels.some((label) => label.id === labelFilter)) return false;
      return true;
    });
  });

  const boardLabels = $derived.by(() => {
    const seen = new Map<string, string>();
    for (const task of tasks) for (const label of task.labels) if (!seen.has(label.id)) seen.set(label.id, label.name);
    return [...seen].map(([id, name]) => ({ id, name }));
  });

  const labelOptions = $derived([
    { value: '', label: '全部标签' },
    ...boardLabels.map((label) => ({ value: label.id, label: label.name }))
  ]);

  // 有没有生效的筛选:决定「重置」是否可点。
  // 看板是**纯客户端实时过滤**(输入即筛,不发请求),所以 keyword 也是「已生效」的,
  // 不需要像服务端搜索那样区分「已输入」与「已提交」—— chips 与列表永远同步,不会撒谎。
  const hasFilters = $derived(Boolean(keyword.trim() || assigneeFilter || labelFilter));

  const activeChips = $derived.by(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    const kw = keyword.trim();
    if (kw) chips.push({ key: 'kw', label: `关键词:${kw}`, clear: () => (keyword = '') });
    if (assigneeFilter)
      chips.push({
        key: 'assignee',
        label:
          assigneeFilter === 'none'
            ? '负责人:未分配'
            : `负责人:${members.find((member) => member.user_id === assigneeFilter)?.display_name ?? assigneeFilter}`,
        clear: () => (assigneeFilter = '')
      });
    if (labelFilter)
      chips.push({
        key: 'label',
        label: `标签:${boardLabels.find((label) => label.id === labelFilter)?.name ?? labelFilter}`,
        clear: () => (labelFilter = '')
      });
    // groupMode(泳道分组)是视图设置、不是筛选条件,所以不进 chips,也不参与 hasFilters。
    return chips;
  });

  function resetFilters() {
    keyword = '';
    assigneeFilter = '';
    labelFilter = '';
  }

  // 页头统计基于全量(未过滤)任务,筛选变化不影响计数;口径与其他任务视图一致。
  const stats = $derived(computeTaskStats(tasks, statuses));

  // Svelte 5 不允许导出派生值,宿主页面经由此函数读取(模板内调用仍保持响应)。
  export function getStats() {
    return stats;
  }

  // 流转豁免与后端一致:超管/项目管理员不受负责人、评审人限制。
  const exempt = $derived(isFlowExempt(meStore.current, members));

  const ordered = (statusId: string) =>
    [...filtered.filter((task) => task.status_id === statusId)]
      .sort((left, right) => left.position - right.position || left.task_number - right.task_number);

  // 子任务卡片需要显示父任务 Key,从全量任务里反查(父卡可能被筛掉)。
  const parentKeyOf = (task: TaskView) =>
    task.parent_task_id ? (tasks.find((item) => item.id === task.parent_task_id)?.task_key ?? null) : null;

  export async function reload() {
    loading = true;
    try {
      // 看板要的是**该项目全部任务**：卡片按 status 分列渲染，且子卡要反查父卡 Key
      // (`parentKeyOf` 依赖完整 tasks)。以前写死 (1, 100) —— 超过 100 条时
      // 后面的任务直接不显示、父 Key 也变 null，且毫无提示。改走会翻页的助手。
      const [statusResponse, taskList, memberResponse, milestoneResponse, periodResponse, depResponse] = await Promise.all([
        listStatuses(projectKey),
        listAllProjectTasks(projectKey),
        listProjectMembers(projectKey),
        listMilestones(projectKey),
        listPeriods(projectKey),
        listProjectDependencies(projectKey)
      ]);
      statuses = statusResponse.data;
      tasks = taskList;
      members = memberResponse.data.items;
      milestones = milestoneResponse.data.items;
      periods = periodResponse.data.items;
      depRefs = buildDependencyRefs(depResponse.data.items);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '看板加载失败');
    } finally {
      loading = false;
    }
  }

  function dragCardStart(event: DragEvent, task: TaskView) {
    draggingId = task.id;
    if (event.dataTransfer) {
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('text/plain', task.task_key);
    }
  }

  function dragCardEnd() {
    draggingId = null;
    dropTarget = null;
  }

  // 落点换算用完整列序:先去掉被拖卡得插入位,再在剩余序列里找 beforeTaskId;
  // beforeTaskId 为 null 表示插到列尾(完整列序的末尾,而非可见末尾)。
  async function drop(statusId: string, beforeTaskId: string | null) {
    const taskId = draggingId;
    dragCardEnd();
    if (!taskId) return;
    const task = tasks.find((item) => item.id === taskId);
    if (!task || task.status_id === statusId && beforeTaskId === taskId) return;
    const withoutDragged = [...tasks.filter((item) => item.status_id === statusId)]
      .sort((left, right) => left.position - right.position || left.task_number - right.task_number)
      .map((item) => item.id)
      .filter((id) => id !== taskId);
    const index = beforeTaskId ? withoutDragged.indexOf(beforeTaskId) : withoutDragged.length;
    await commitMove(task, statusId, withoutDragged, index < 0 ? withoutDragged.length : index);
  }

  async function commitMove(task: TaskView, statusId: string, columnIds: string[], index: number) {
    // 缺陷拖进完成列要先定关闭结论，取消则整次拖拽作废。
    const targetCategory = statuses.find((status) => status.id === statusId)?.category;
    const resolution = await askResolution(task.task_type, targetCategory, task.resolution);
    if (resolution === null) return;
    const snapshot = tasks;
    const finalOrder = [...columnIds];
    finalOrder.splice(index, 0, task.id);
    // 乐观更新:两列顺序即服务端重编号结果,失败整体回滚。
    tasks = tasks.map((item) => {
      if (item.id === task.id) return { ...item, status_id: statusId, position: finalOrder.indexOf(item.id) };
      if (finalOrder.includes(item.id)) return { ...item, position: finalOrder.indexOf(item.id) };
      return item;
    });
    try {
      await moveTask(task.task_key, statusId, index, resolution ? { resolution } : undefined);
    } catch (error) {
      tasks = snapshot;
      if (error instanceof ApiClientError) {
        const parsed = parseHandoffFailure(error.message);
        if (parsed) {
          // 看板没维护 handovers 状态 → 弹窗前先拉一次该任务的最新交接单(用户已取消就跳过)
          let wikiId: string | undefined = undefined;
          let roundNo: number | undefined = undefined;
          if (parsed.handover.exists) {
            try {
              const res = await listHandovers(task.task_key);
              const latest = res.data[0];
              wikiId = latest?.wiki_id;
              roundNo = latest?.round_no;
            } catch { /* 拉失败也照弹,wiki_id 为空时按"创建再打开"走 */ }
          }
          parsed.handover.wiki_id = wikiId;
          parsed.handover.round_no = roundNo;

          const decision = await handoffDialog(parsed);
          if (decision === 'open_wiki' && wikiId) {
            window.open(`/wiki/${wikiId}?project=${encodeURIComponent(projectKey)}`, '_blank', 'noopener');
          } else if (decision === 'create_and_open' || (decision === 'open_wiki' && !wikiId)) {
            try {
              const created = (await createHandover(task.task_key)).data;
              window.open(`/wiki/${created.wiki_id}?project=${encodeURIComponent(projectKey)}`, '_blank', 'noopener');
            } catch (e) {
              toast.error(e instanceof ApiClientError ? e.message : '创建交接单失败');
            }
          }
          // decision === 'later' → 什么也不做
          return;
        }
      }
      toast.error(error instanceof ApiClientError ? error.message : '任务移动失败,已还原');
    }
  }

  // 拖拽是状态流转入口之一:非负责人非评审人的普通成员禁拖,后端校验兜底。
  const canDrag = (task: TaskView) =>
    exempt || task.reviewer_id === meStore.current?.id || task.assignee_id === meStore.current?.id;

  // 删除权限与后端一致:仅项目管理员(含超管)或任务创建人,其他成员不显示删除项。
  const canDelete = (task: TaskView) => canDeleteTask(meStore.current, members, task);

  // 复制要求任务写权限(后端 copy_task → require_write_role,Member+);
  // 与「删除」的判据(Manager+ 或创建人)分开 —— 镜像 domain/permissions.rs 的 require_task_write。
  const canWrite = $derived(canWriteTask(meStore.current, members));

  // 完成列新建任务需要评审人身份,而新任务还没有评审人,仅对豁免角色开放。
  const canQuickAdd = (status: ProjectStatus) => exempt || status.category !== 'done';

  async function quickAdd(statusId: string, title: string) {
    // 看板快捷新建默认落进开启中的周期,其次第一个未关闭周期;无可选周期则不传(后端放行)。
    const preferred = periods.find((item) => item.status === 'active') ?? periods.find((item) => item.status !== 'closed');
    if (!pendingQuickAddId) pendingQuickAddId = crypto.randomUUID();
    try {
      const created = (await createTask(projectKey, {
        title,
        status_id: statusId,
        period_ids: preferred ? [preferred.id] : undefined,
        client_request_id: pendingQuickAddId
      })).data;
      pendingQuickAddId = '';
      tasks = [...tasks, created];
      return true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务创建失败');
      return false;
    }
  }

  // 卡片删除:与列表视图一致的逻辑删除(回收站可恢复),成功后本地剔除不重拉。
  async function removeTask(task: TaskView) {
    if (busyKey) return;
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
    busyKey = task.task_key;
    try {
      await deleteTask(task.task_key, '用户从看板删除任务');
      tasks = tasks.filter((item) => item.id !== task.id);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务删除失败');
    } finally {
      busyKey = null;
    }
  }

  // 卡片复制:后端复制字段与标签,评论/附件/依赖不随行。
  // 与列表视图一致 —— **不跳转**,重拉看板把新卡片带出来,并把新编号 toast 出来。
  async function duplicateTask(task: TaskView) {
    if (busyKey) return;
    busyKey = task.task_key;
    try {
      const created = (await copyTask(task.task_key)).data;
      toast.success(`已复制为 ${created.task_key}`);
      await reload();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务复制失败');
    } finally {
      busyKey = null;
    }
  }

  // 初次加载由宿主页面的 bindReload 触发,这里不再挂 onMount 以免重复请求。
</script>

{#if loading}
  <div class="state-box">正在加载看板…</div>
{:else}
  {#if statuses.length}
    <div class="filter-bar">
      <form class="filter-search" onsubmit={(event) => event.preventDefault()}>
        <input class="field" bind:value={keyword} placeholder="搜索标题或编号" aria-label="看板搜索" />
      </form>
      <Dropdown
        value={assigneeFilter}
        options={assigneeOptions}
        placeholder="负责人"
        ariaLabel="按负责人筛选"
        class="boxed"
        onselect={(value) => (assigneeFilter = value)}
      />
      <Dropdown
        value={labelFilter}
        options={labelOptions}
        placeholder="标签"
        ariaLabel="按标签筛选"
        class="boxed"
        onselect={(value) => (labelFilter = value)}
      />
      <!-- 「泳道分组」是视图设置、不是筛选条件:用竖线隔开。
           位置放在「重置」之前,让「重置」保持是整行最后一个控件(与其余 5 个筛选区一致)。 -->
      <span class="filter-sep" aria-hidden="true"></span>
      <div class="group-label">
        泳道分组
        <Dropdown
          value={groupMode}
          options={groupOptions}
          ariaLabel="看板分组方式"
          class="boxed"
          onselect={(value) => (groupMode = value as typeof groupMode)}
        />
      </div>
      <button class="btn btn-secondary filter-reset" type="button" onclick={resetFilters} disabled={!hasFilters}>重置</button>
    </div>

    <div class="filter-chips">
      {#if activeChips.length}<span class="filter-count">已选 {activeChips.length} 项</span>
        {#each activeChips as chip (chip.key)}<span class="filter-tag">{chip.label}<button type="button" aria-label="取消筛选" onclick={chip.clear}>×</button></span>{/each}
      {/if}
      <span class="filter-total">共 {filtered.length} 条</span>
    </div>
    <section class="board-columns">
      {#each statuses as status (status.id)}
        <BoardColumn
          {status}
          tasks={ordered(status.id)}
          {dropTarget}
          {draggingId}
          {groupOf}
          {depRefs}
          candrag={canDrag}
          candelete={canDelete}
          canduplicate={canWrite}
          busyid={busyKey}
          canquickadd={canQuickAdd(status)}
          ondragcardstart={dragCardStart}
          ondragcardend={dragCardEnd}
          onover={(statusId, beforeTaskId) => (dropTarget = { statusId, beforeTaskId })}
          onleave={(statusId) => { if (dropTarget?.statusId === statusId) dropTarget = null; }}
          ondrop={drop}
          onquickadd={quickAdd}
          onduplicate={duplicateTask}
          ondelete={removeTask}
          {parentKeyOf}
        />
      {/each}
    </section>
  {:else}
    <div class="state-box">当前项目还没有状态。</div>
  {/if}
{/if}

<style>
  .board-columns {
    display: flex;
    gap: 12px;
    overflow-x: auto;
    padding-bottom: 8px;
    align-items: flex-start;
  }
  /* 筛选行已统一到 components.css 的 .filter-bar(flex + wrap + gap 8px,控件全 36px)。
     这里只剩「泳道分组」这一个**视图设置**控件的局部样式:12px 弱化标签 + 内嵌下拉。
     注意下拉在 .group-label 内部,不是 .filter-bar 的直接子元素,所以不吃那条
     `> button.dd-trigger.boxed` 的宽度覆盖,而是靠这里的 flex:1 自适应。 */
  .group-label { display: flex; align-items: center; gap: 6px; min-width: 0; font-size: 12px; color: var(--color-text-muted); font-weight: 500; white-space: nowrap; }
  .group-label :global(.dd-trigger) { flex: 1; min-width: 0; }
  .state-box { display: grid; place-items: center; min-height: 220px; color: var(--color-text-muted); }
</style>
