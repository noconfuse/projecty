<script lang="ts">
  import { page } from '$app/state';
  import { onMount } from 'svelte';
  import PeriodStatusPill from '$lib/components/PeriodStatusPill.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import { listPeriods, createPeriod, updatePeriod, startPeriod, closePeriod, deferPeriodTasks, deletePeriod } from '$lib/api/periods';
  import { createTask, listTasks } from '$lib/api/tasks';
  import { listProjectMembers, listStatuses } from '$lib/api/projects';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { canWriteTask } from '$lib/features/task-permissions';
  import DatePicker from '$lib/components/DatePicker.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import type { Period, ProjectMember, ProjectStatus, TaskView } from '$lib/api/types';

  const projectKey = $derived(String(page.params.projectKey ?? ''));
  let periods = $state<Period[]>([]);
  let statuses = $state<ProjectStatus[]>([]);
  let members = $state<ProjectMember[]>([]);
  let name = $state('');
  let startDate = $state('');
  let endDate = $state('');
  let loading = $state(true);
  let saving = $state(false);
  // 新建改为按钮+弹窗:行内表单与筛选栏视觉同构易被误认,空名静默 return 无任何反馈。
  let formOpen = $state(false);
  // 编辑周期弹窗:行内不再嵌表单控件(里程碑下拉已移除),统一走弹窗修改。
  let editTarget = $state<Period | null>(null);
  let editName = $state('');
  let editStart = $state('');
  let editEnd = $state('');
  let editSaving = $state(false);
  // 周期内建任务同样收进弹窗:标题 + 周期下拉,创建即关联。
  let taskFormOpen = $state(false);
  let taskTitle = $state('');
  let taskPeriodId = $state('');
  let taskSaving = $state(false);
  // 幂等(docs/21):同一次提交重试复用同一个 client_request_id,成功后清空。
  let taskRequestId = $state('');
  // 周期行内展开任务列表:懒加载 + 按周期缓存,完成后已 done 的折叠。
  let expandedPeriodId = $state<string | null>(null);
  let taskCache = $state<Record<string, TaskView[]>>({});
  let tasksBusy = $state(false);
  let tasksHasMore = $state(false);
  // 关闭被未完成任务阻塞时,行内浮出「顺延未完成任务并关闭」提示卡。
  let closeBlocked = $state<Period | null>(null);
  let deferCloseBusy = $state(false);

  const openPeriods = $derived(periods.filter((item) => item.status !== 'closed'));
  const activeCount = $derived(periods.filter((item) => item.status === 'active').length);
  const riskCount = $derived(periods.filter((item) => item.health === 'at_risk' || item.health === 'off_track').length);

  const HEALTH_LABEL: Record<string, string> = {
    closed: '已关闭',
    on_track: '正常',
    at_risk: '有风险',
    off_track: '落后',
    none: '无日期',
  };
  const HEALTH_CLASS: Record<string, string> = {
    closed: 'health-closed',
    on_track: 'health-ok',
    at_risk: 'health-risk',
    off_track: 'health-off',
    none: 'health-none',
  };

  // 权限:本页有**两套门槛** —— 周期自身的增删改/开启关闭是 Manager+;
  // ⚠️ 展开区「＋新建任务」是 **Member+**(`tasks::create` → `authz::require_task_write`),别混。
  // ⚠️ 与 `settings/+page.svelte` 的 `canEdit`、`members/+page.svelte` 的 `canManage` 同一套房规。
  //    后端 `periods/service.rs` 的**全部写操作都是 `require_manager`**
  //    (create:148 / update:189 / start:238 / close:280 / defer_tasks:321 / delete:374)。
  //    本页此前**一处门禁都没有** ⇒ 只能看项目的人也会看到「＋新建 / 开启 / 关闭 / ⋮」,点一次 403 一次。
  const canManage = $derived.by(() => {
    if (meStore.isAdmin) return true;
    const meId = meStore.current?.id;
    if (!meId) return false;
    return members.some((m) => m.user_id === meId && m.role === 'manager' && !m.revoked_at);
  });
  // 建任务复用唯一出口(`lib/features/task-permissions.ts`),别内联写回去。
  const canWrite = $derived(canWriteTask(meStore.current, members));

  onMount(load);
  async function load() {
    try {
      const [periodsRes, statusesRes] = await Promise.all([
        listPeriods(projectKey),
        listStatuses(projectKey),
      ]);
      periods = periodsRes.data.items;
      statuses = statusesRes.data;
      taskCache = {};
    } catch (e) {
      toastErr(e, '周期加载失败');
    } finally {
      // ⚠️ 顺序有意为之:成员列表是 `canManage`/`canWrite` 的依赖,必须在 `loading` 落下前就绪,
      //    否则门禁按钮首帧会闪一下。取不到就保持空(宁可少显示入口)。
      try { members = (await listProjectMembers(projectKey)).data.items; } catch { /* 忽略 */ }
      loading = false;
    }
  }

  function openForm() {
    if (!canManage) return;
    name = '';
    startDate = '';
    endDate = '';
    formOpen = true;
  }

  async function add() {
    if (!canManage) return;
    if (!name.trim()) {
      toast.error('请输入周期名称');
      return;
    }
    saving = true;
    try {
      await createPeriod(projectKey, {
        name: name.trim(),
        start_date: startDate || null,
        end_date: endDate || null,
      });
      formOpen = false;
      await load();
    } catch (e) {
      toastErr(e, '创建周期失败');
    } finally {
      saving = false;
    }
  }

  function openEdit(item: Period) {
    if (!canManage) return;
    editTarget = item;
    editName = item.name;
    editStart = item.start_date ?? '';
    editEnd = item.end_date ?? '';
  }

  async function saveEdit() {
    if (!canManage) return;
    if (!editTarget) return;
    if (!editName.trim()) {
      toast.error('请输入周期名称');
      return;
    }
    editSaving = true;
    try {
      await updatePeriod(editTarget.id, {
        name: editName.trim(),
        start_date: editStart || null,
        end_date: editEnd || null,
      });
      editTarget = null;
      await load();
    } catch (e) {
      toastErr(e, '保存周期失败');
    } finally {
      editSaving = false;
    }
  }

  function dateRange(item: Period) {
    if (!item.start_date && !item.end_date) return '未设置日期';
    const start = item.start_date ?? '—';
    const end = item.end_date ?? '—';
    return `${start} ~ ${end}`;
  }

  // 行尾 ⋯ 菜单:低频/危险操作收进去,行上只保留主操作(开启/关闭)。
  const menuActions = (item: Period) => {
    const list: { value: string; label: string; danger?: boolean }[] = [];
    if (item.status !== 'closed') list.push({ value: 'edit', label: '编辑周期' });
    list.push({ value: 'delete', label: '删除周期', danger: true });
    return list;
  };

  function handleMenu(item: Period, value: string) {
    if (value === 'edit') {
      openEdit(item);
    } else if (value === 'delete') {
      remove(item);
    }
  }

  async function start(item: Period) {
    if (!canManage) return;
    try {
      await startPeriod(item.id);
      await load();
    } catch (e) {
      toastErr(e, '开启周期失败');
    }
  }

  async function close(item: Period) {
    if (!canManage) return;
    const ok = await confirmDialog({
      title: '关闭周期',
      message: `确定关闭周期“${item.name}”吗？关闭后周期归档，不可再修改或关联新任务，且要求周期内任务全部完成。`,
      confirmLabel: '关闭',
      danger: true,
    });
    if (!ok) return;
    try {
      await closePeriod(item.id);
      closeBlocked = null;
      await load();
    } catch (e) {
      const message = e instanceof Error ? e.message : '关闭周期失败';
      if (message.includes('完成或顺延')) {
        // 未完成/未顺延任务阻塞:浮出提示卡,引导一键顺延后再关。
        closeBlocked = item;
      } else {
        toast.error(message);
      }
    }
  }

  async function deferAndClose(item: Period) {
    if (!canManage) return;
    if (deferCloseBusy) return;
    deferCloseBusy = true;
    try {
      await deferPeriodTasks(item.id);
      await closePeriod(item.id);
      closeBlocked = null;
      await load();
    } catch (e) {
      toastErr(e, '顺延并关闭失败');
    } finally {
      deferCloseBusy = false;
    }
  }

  async function remove(item: Period) {
    if (!canManage) return;
    const ok = await confirmDialog({
      title: '删除周期',
      message: `确定删除周期“${item.name}”吗？任务的周期关联会被解除。`,
      confirmLabel: '删除',
      danger: true,
    });
    if (!ok) return;
    try {
      await deletePeriod(item.id);
      await load();
    } catch (e) {
      toastErr(e, '删除周期失败');
    }
  }

  // 展开区底部「新建任务」入口,预选该周期。
  function openTaskForm(period: Period) {
    if (!canWrite) return;
    taskTitle = '';
    taskPeriodId = period.id;
    taskFormOpen = true;
  }

  async function addTask() {
    if (!canWrite) return;
    if (!taskTitle.trim()) {
      toast.error('请输入任务标题');
      return;
    }
    if (!taskPeriodId) {
      toast.error('请选择所属周期');
      return;
    }
    taskSaving = true;
    if (!taskRequestId) taskRequestId = crypto.randomUUID();
    try {
      await createTask(projectKey, { title: taskTitle.trim(), period_ids: [taskPeriodId], client_request_id: taskRequestId });
      taskRequestId = '';
      taskTitle = '';
      taskFormOpen = false;
      taskCache = {};
      await load();
      // 缓存已清空:当前展开的周期需立即重拉,否则展开区被空缓存顶成「暂无任务」
      if (expandedPeriodId) await fetchTasks(expandedPeriodId);
    } catch (e) {
      toastErr(e, '创建任务失败');
    } finally {
      taskSaving = false;
    }
  }

  const statusName = (task: TaskView) => statuses.find((item) => item.id === task.status_id)?.name ?? '';
  const expandedTasks = $derived(expandedPeriodId ? taskCache[expandedPeriodId] ?? [] : []);
  const openTasks = $derived(expandedTasks.filter((task) => !statuses.some((item) => item.id === task.status_id && item.category === 'done')));
  const doneTasks = $derived(expandedTasks.filter((task) => statuses.some((item) => item.id === task.status_id && item.category === 'done')));
  // 该周期上的关联是否已顺延/是否跨多周期,用于展开行的角标。
  const deferredIn = (task: TaskView, periodId: string) => !!task.periods.find((item) => item.id === periodId)?.deferred_at;

  async function fetchTasks(periodId: string) {
    tasksBusy = true;
    try {
      const res = await listTasks(projectKey, 1, 100, { periodId });
      taskCache[periodId] = res.data.items;
      tasksHasMore = res.data.has_more;
    } catch (e) {
      toastErr(e, '任务加载失败');
    } finally {
      tasksBusy = false;
    }
  }

  async function toggleTasks(item: Period) {
    if (expandedPeriodId === item.id) {
      expandedPeriodId = null;
      return;
    }
    expandedPeriodId = item.id;
    tasksHasMore = false;
    if (taskCache[item.id]) return;
    await fetchTasks(item.id);
  }
</script>
<!-- 页头:左侧周期统计,右侧新建入口(按钮+弹窗,避免行内表单被误认为筛选栏) -->
<div class="page-head">
  <div class="meta-row">
    <span class="meta-item">共 {periods.length} 个周期</span>
    {#if activeCount > 0}
      <span class="sep">·</span>
      <span class="meta-item">{activeCount} 个开启中</span>
    {/if}
    {#if riskCount > 0}
      <span class="sep">·</span>
      <span class="meta-item danger">{riskCount} 有风险</span>
    {/if}
  </div>
  <div class="header-actions">
    {#if canManage}
      <button class="btn btn-primary btn-sm" onclick={openForm}>＋ 新建周期</button>
    {/if}
  </div>
</div>
{#if loading}
  <LoadingState label="正在加载周期…" />
{:else}
  <section class="workspace-card period-list">
    {#each periods as item (item.id)}
      <div class="period-block" class:closed={item.status === 'closed'}>
        <!-- 整行可点 = 展开/收起(视图开关);行内操作按钮各自 stopPropagation -->
        <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
        <div
          class="period-row"
          role="button"
          tabindex="0"
          aria-expanded={expandedPeriodId === item.id}
          onclick={() => toggleTasks(item)}
          onkeydown={(event) => {
            if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
              event.preventDefault();
              toggleTasks(item);
            }
          }}
        >
          <button
            type="button"
            class="chevron"
            class:open={expandedPeriodId === item.id}
            aria-label={expandedPeriodId === item.id ? '收起任务' : '展开任务'}
            onclick={(event) => { event.stopPropagation(); toggleTasks(item); }}
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 6 15 12 9 18" /></svg>
          </button>
          <strong class="period-name">{item.name}</strong>
          <span class="period-meta">
            {#if item.status !== 'closed' && item.days_remaining != null}
              {#if item.days_remaining > 0}
                <span class="days" class:risk={item.health === 'off_track'}>{item.days_remaining}d 剩</span>
              {:else if item.days_remaining === 0}
                <span class="days risk">今天截止</span>
              {:else}
                <span class="days risk">逾期 {-item.days_remaining}d</span>
              {/if}
              <span class="sep-dot">·</span>
            {/if}
            <span class="pct-task">{item.progress_percent ?? 0}% 任务</span>
            {#if item.health !== 'closed' && item.health !== 'none' && (item.time_percent ?? 0) > 0}
              <span class="pct-time">/ {item.time_percent}% 时间</span>
            {/if}
          </span>
          <span class="health-badge {HEALTH_CLASS[item.health] ?? 'health-none'}">{HEALTH_LABEL[item.health] ?? item.health}</span>
          <PeriodStatusPill status={item.status} />
          {#if canManage && item.status === 'planned'}
            <button type="button" class="btn-quiet" onclick={(event) => { event.stopPropagation(); start(item); }}>开启</button>
          {/if}
          {#if canManage && item.status === 'active'}
            <button type="button" class="btn-quiet" onclick={(event) => { event.stopPropagation(); close(item); }}>关闭</button>
          {/if}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          {#if canManage}
            <span class="menu-wrap" onclick={(event) => event.stopPropagation()}>
              <ActionMenu actions={menuActions(item)} onselect={(value) => handleMenu(item, value)} ariaLabel="周期操作" />
            </span>
          {/if}
        </div>
        {#if closeBlocked?.id === item.id}
          <div class="close-blocked">
            <p>周期内仍有未完成的任务。可将其全部顺延到下一个周期后关闭；跨周期与已完成的任务不受影响。</p>
            <div class="close-blocked-actions">
              <button class="btn btn-primary" onclick={() => deferAndClose(item)} disabled={deferCloseBusy}>{deferCloseBusy ? '处理中…' : '顺延未完成任务并关闭'}</button>
              <button class="btn btn-secondary" onclick={() => (closeBlocked = null)}>取消</button>
            </div>
          </div>
        {/if}
        <!-- 展开区:grid-template-rows 0fr/1fr 过渡,内容缩进与周期名对齐,去灰底 -->
        <div class="tasks-wrap" class:open={expandedPeriodId === item.id}>
          <div class="tasks-inner">
            {#if expandedPeriodId === item.id}
              <div class="period-task-list">
                {#if tasksBusy}
                  <p class="task-loading">正在加载任务…</p>
                {:else}
                  {#if expandedTasks.length > 0}
                    {#each openTasks as task (task.id)}
                      <a class="period-task-row" href={`/tasks/${encodeURIComponent(task.task_key)}`}>
                        <span class="task-key">{task.task_key}</span>
                        <span class="task-title">{task.title}</span>
                        {#if deferredIn(task, item.id)}<span class="task-flag deferred">已顺延</span>{/if}
                        {#if task.periods.length > 1}<span class="task-flag">跨周期</span>{/if}
                        <span class="task-status">{statusName(task)}</span>
                      </a>
                    {/each}
                    {#if doneTasks.length}
                      <details class="done-group">
                        <summary>已完成 {doneTasks.length}</summary>
                        {#each doneTasks as task (task.id)}
                          <a class="period-task-row done" href={`/tasks/${encodeURIComponent(task.task_key)}`}>
                            <span class="task-key">{task.task_key}</span>
                            <span class="task-title">{task.title}</span>
                            <span class="task-status">{statusName(task)}</span>
                          </a>
                        {/each}
                      </details>
                    {/if}
                    {#if tasksHasMore}
                      <p class="task-more">任务较多，仅显示前 100 条，<a href={`/projects/${encodeURIComponent(projectKey)}/tasks?period_id=${item.id}`}>去任务页查看全部</a></p>
                    {/if}
                  {/if}
                  {#if canWrite && item.status !== 'closed'}
                    <button type="button" class="add-task" onclick={() => openTaskForm(item)}>＋ 新建任务</button>
                  {/if}
                {/if}
              </div>
            {/if}
          </div>
        </div>
      </div>
    {:else}
      <EmptyState title="还没有周期" size="sm" />
    {/each}
  </section>
{/if}

<!-- 新建周期弹窗 -->
<Modal open={formOpen} title="新建周期" width={440} onClose={() => (formOpen = false)}>
  <form id="period-create-form" class="form-stack" onsubmit={(event) => { event.preventDefault(); add(); }}>
    <label>
      <span>周期名称 <em>*</em></span>
      <input bind:value={name} placeholder="例如：9 月第 3 周" aria-label="周期名称" />
    </label>
    <div class="modal-row">
      <label>
        <span>开始日期</span>
        <DatePicker value={startDate || null} withTime={false} placeholder="选择日期" ariaLabel="开始日期" class="boxed" onchange={(iso) => (startDate = iso ?? '')} />
      </label>
      <label>
        <span>结束日期</span>
        <DatePicker value={endDate || null} withTime={false} placeholder="选择日期" ariaLabel="结束日期" class="boxed" onchange={(iso) => (endDate = iso ?? '')} />
      </label>
    </div>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (formOpen = false)}>取消</button>
    <button class="btn btn-primary" type="submit" form="period-create-form" disabled={saving}>{saving ? '创建中…' : '创建周期'}</button>
  {/snippet}
</Modal>

<!-- 编辑周期弹窗 -->
<Modal open={editTarget !== null} title="编辑周期" width={440} onClose={() => (editTarget = null)}>
  <form id="period-edit-form" class="form-stack" onsubmit={(event) => { event.preventDefault(); saveEdit(); }}>
    <label>
      <span>周期名称 <em>*</em></span>
      <input bind:value={editName} placeholder="例如：9 月第 3 周" aria-label="周期名称" />
    </label>
    <div class="modal-row">
      <label>
        <span>开始日期</span>
        <DatePicker value={editStart || null} withTime={false} placeholder="选择日期" ariaLabel="开始日期" class="boxed" onchange={(iso) => (editStart = iso ?? '')} />
      </label>
      <label>
        <span>结束日期</span>
        <DatePicker value={editEnd || null} withTime={false} placeholder="选择日期" ariaLabel="结束日期" class="boxed" onchange={(iso) => (editEnd = iso ?? '')} />
      </label>
    </div>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (editTarget = null)}>取消</button>
    <button class="btn btn-primary" type="submit" form="period-edit-form" disabled={editSaving}>{editSaving ? '保存中…' : '保存'}</button>
  {/snippet}
</Modal>

<!-- 新建周期任务弹窗 -->
<Modal open={taskFormOpen} title="新建周期任务" width={440} onClose={() => (taskFormOpen = false)}>
  <form id="period-task-form" class="form-stack" onsubmit={(event) => { event.preventDefault(); addTask(); }}>
    <label>
      <span>任务标题 <em>*</em></span>
      <input bind:value={taskTitle} placeholder="要做什么？" aria-label="任务标题" />
    </label>
    <label>
      <span>所属周期</span>
      <Dropdown
        value={taskPeriodId}
        options={openPeriods.map((item) => ({ value: item.id, label: `${item.name}${item.status === 'active' ? '（开启中）' : ''}` }))}
        ariaLabel="所属周期"
        class="boxed"
        onselect={(value) => (taskPeriodId = value)}
      />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (taskFormOpen = false)}>取消</button>
    <button class="btn btn-primary" type="submit" form="period-task-form" disabled={taskSaving}>{taskSaving ? '创建中…' : '创建任务'}</button>
  {/snippet}
</Modal>

<style>
  .form-stack label { font-size: 13px; }
  .form-stack label > span { color: var(--color-text-secondary); font-weight: 500; }
  .form-stack em { color: var(--color-danger); font-style: normal; }
  .modal-row { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }

  .period-list { display: grid; gap: 4px; }
  .period-block { border-bottom: 1px solid var(--color-border); }
  .period-block:last-child { border-bottom: 0; }
  .period-block.closed { opacity: 0.75; }

  /* 行:chevron 行首 = 展开开关(Notion toggle 惯例),整行可点;
     不做整行 hover 底色——负 margin 会让底色溢出到卡片 padding 区,与分隔线错位 */
  .period-row {
    display: flex; align-items: center; gap: 10px;
    padding: 10px 0;
    border-radius: 8px; cursor: pointer;
  }
  .period-row:focus-visible { outline: 2px solid var(--color-primary); outline-offset: -2px; }
  .chevron {
    display: inline-flex; align-items: center; justify-content: center;
    flex: 0 0 auto; width: 26px; height: 26px; padding: 0;
    border: 0; border-radius: 6px;
    background: transparent; color: var(--color-text-muted); cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  .chevron:hover { background: var(--color-border-weak, var(--color-border)); color: var(--color-text); }
  .chevron svg { width: 15px; height: 15px; display: block; transition: transform var(--transition-fast); }
  .chevron.open svg { transform: rotate(90deg); }
  .period-name { font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .period-meta {
    margin-left: auto; flex: 0 0 auto;
    display: inline-flex; align-items: center; gap: 6px;
    color: var(--color-text-muted); font-size: 12.5px; white-space: nowrap;
  }
  .period-meta .days { font-weight: 500; color: var(--color-text-secondary); }
  .period-meta .days.risk { color: var(--color-danger); }
  .period-meta .sep-dot { opacity: 0.4; }
  .period-meta .pct-task { color: var(--color-text-secondary); font-weight: 500; }
  .period-meta .pct-time { color: var(--color-text-muted); opacity: 0.8; }

  .health-badge {
    flex: 0 0 auto; padding: 2px 8px; border-radius: 999px;
    font-size: 11px; font-weight: 500; white-space: nowrap;
    background: var(--color-bg-muted); color: var(--color-text-muted);
  }
  .health-badge.health-closed { background: var(--color-hover); color: var(--color-text-muted); }
  .health-badge.health-ok { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .health-badge.health-risk { background: color-mix(in srgb, var(--color-warning) 14%, transparent); color: var(--color-warning); }
  .health-badge.health-off { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); }
  .health-badge.health-none { background: var(--color-bg-muted); color: var(--color-text-muted); }

  /* 主操作:安静灰按钮,常态显示,不抢名称的视觉层级 */
  .btn-quiet {
    flex: 0 0 auto; padding: 4px 12px;
    border: 1px solid var(--color-border); border-radius: 6px;
    background: transparent; color: var(--color-text-secondary);
    font-size: 13px; cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
  }
  .btn-quiet:hover { color: var(--color-text); background: var(--color-surface); border-color: var(--color-text-muted); }
  .menu-wrap { flex: 0 0 auto; display: inline-flex; }

  .close-blocked { display: grid; gap: 10px; margin: 0 0 12px 36px; padding: 12px 14px; border: 1px solid var(--color-warning); border-radius: 8px; background: color-mix(in srgb, var(--color-warning) 8%, transparent); }
  .close-blocked p { margin: 0; color: var(--color-text-secondary); font-size: 13px; }
  .close-blocked-actions { display: flex; align-items: center; gap: 12px; }

  /* 展开区:0fr/1fr 高度过渡;内容缩进 36px 与周期名对齐,顶部分隔线代替灰底 */
  .tasks-wrap { display: grid; grid-template-rows: 0fr; transition: grid-template-rows 0.25s ease; }
  .tasks-wrap.open { grid-template-rows: 1fr; }
  .tasks-inner { overflow: hidden; min-height: 0; }
  .period-task-list { display: grid; gap: 2px; margin: 0 0 10px 36px; padding: 10px 0 6px; border-top: 1px solid var(--color-border); }
  .task-loading { margin: 0; color: var(--color-text-muted); font-size: 13px; }
  /* 任务行保留 hover(链接需要反馈),但去掉负 margin,底色收敛在列表边界内 */
  .period-task-row { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: 6px; text-decoration: none; color: inherit; }
  .period-task-row:hover { background: var(--color-hover); }
  .period-task-row.done { opacity: 0.7; }
  .task-key { color: var(--color-text-muted); font-size: 12px; font-family: monospace; }
  .task-title { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .task-flag { flex: 0 0 auto; padding: 1px 8px; border-radius: 999px; font-size: 11px; background: var(--color-border); color: var(--color-text-secondary); }
  .task-flag.deferred { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .task-status { flex: 0 0 auto; color: var(--color-text-muted); font-size: 12px; }
  .done-group { padding: 4px 0; }
  .done-group summary { cursor: pointer; color: var(--color-text-muted); font-size: 13px; padding: 4px 0; }
  .task-more { margin: 4px 0 0; color: var(--color-text-muted); font-size: 12px; }
  .task-more a { color: var(--color-text-secondary); }

  /* 新建任务入口放展开区底部(Linear「Add issue」模式) */
  .add-task {
    display: flex; align-items: center;
    margin: 2px 0 0; padding: 6px 8px;
    border: 0; border-radius: 6px;
    background: transparent; color: var(--color-text-muted);
    font-size: 13px; text-align: left; cursor: pointer;
  }
  .add-task:hover { background: var(--color-hover); color: var(--color-text); }

  @media (max-width: 720px) {
    .period-meta { display: none; }
    .period-name { flex: 1; }
    .modal-row { grid-template-columns: 1fr; }
  }
</style>
