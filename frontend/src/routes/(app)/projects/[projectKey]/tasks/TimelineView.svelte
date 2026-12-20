<script lang="ts">
  import type { Snippet } from 'svelte';
  import { listProjectMembers, listStatuses } from '$lib/api/projects';
  import { copyTask, deleteTask, listAllProjectTasks, listProjectDependencies } from '$lib/api/tasks';
  import { listMilestones } from '$lib/api/milestones';
  import type { Milestone, ProjectDependencyEdge, ProjectMember, ProjectStatus, TaskView } from '$lib/api/types';
  import { ApiClientError } from '$lib/api/client';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import TaskCreateModal from '$lib/features/task-create/TaskCreateModal.svelte';
  import TaskPageHead from './TaskPageHead.svelte';
  import { chainGuide } from '$lib/features/task-create/chain-guide.svelte';
  import { canDeleteTask, canWriteTask } from '$lib/features/task-permissions';
  import { computeTaskStats } from '$lib/features/task-stats';

  interface Props {
    projectKey: string;
    /** 视图切换分段控件,由 tasks 外壳提供,渲染在页头 meta 行首位。 */
    viewSwitch: Snippet;
  }

  let { projectKey, viewSwitch }: Props = $props();

  const DAY_MS = 24 * 60 * 60 * 1000;
  const ROW_H = 40;
  // 标签列宽:84(编号) + 144(标题) + 28(行内 ⋮) + 2×8(gap) + 14/6(padding) = 292。
  // 2026-10-04 加行内 ⋮ 时从 260 调到 292 —— 否则标题列被挤到 111px,甘特行标题全被截断。
  const LABEL_W = 292;

  type Zoom = 'day' | 'week' | 'month';

  let tasks = $state<TaskView[]>([]);
  let statuses = $state<ProjectStatus[]>([]);
  let milestones = $state<Milestone[]>([]);
  let edges = $state<ProjectDependencyEdge[]>([]);
  let members = $state<ProjectMember[]>([]);
  let loading = $state(true);
  // 复制/删除进行中:置灰该行的 ⋮,防连点。
  let busyKey = $state<string | null>(null);
  let createOpen = $state(false);
  // 阶段链新手引导：气泡点「开始」后由当前视图打开新建任务弹窗，直进阶段链表单。
  let guideMode = $state(false);
  $effect(() => {
    if (chainGuide.consumeLaunch()) {
      guideMode = true;
      createOpen = true;
    }
  });
  let unscheduledOpen = $state(false);
  // 日/周/月三档粒度:天宽随档位联动,轴刻度、bar、依赖线随之自动重算。
  let zoom = $state<Zoom>('day');
  const DAY_W = $derived(zoom === 'day' ? 32 : zoom === 'week' ? 12 : 4);

  const startOfDay = (value: number) => Math.floor(value / DAY_MS) * DAY_MS;
  const statusOf = (task: TaskView) => statuses.find((status) => status.id === task.status_id);
  const isDone = (task: TaskView) => statusOf(task)?.category === 'done';
  const isOverdue = (task: TaskView) => Boolean(task.due_at && !isDone(task) && new Date(task.due_at) < new Date());
  // 甘特 bar 的状态色口径：与 StatusBadge 的 5 态 cat-* 完全一致（todo 橙 / active 主色 /
  // review 紫 / done 绿 / canceled 红），未知或状态被删回落 todo。此前除 done 外全染主色，
  // 同一任务在看板是绿/橙、到甘特却一个样 —— 接上全局口径消掉这层信息损失。
  const statusCategory = (task: TaskView) => {
    const cat = statusOf(task)?.category;
    return cat === 'active' || cat === 'review' || cat === 'done' || cat === 'canceled' ? cat : 'todo';
  };

  // 有排期(开始或截止)的任务进入甘特行,按开始/截止排序;其余沉底为普通清单。
  const scheduled = $derived(
    tasks
      .filter((task) => task.start_at || task.due_at)
      .sort((left, right) => {
        const lv = new Date(left.start_at ?? left.due_at ?? 0).getTime();
        const rv = new Date(right.start_at ?? right.due_at ?? 0).getTime();
        return lv - rv;
      })
  );
  const unscheduled = $derived(tasks.filter((task) => !task.start_at && !task.due_at));
  const stats = $derived(computeTaskStats(tasks, statuses));

  // 日期窗口:覆盖全部排期与里程碑,尾部留 7 天余量。
  const range = $derived.by(() => {
    const points: number[] = [];
    for (const task of scheduled) {
      points.push(new Date(task.start_at ?? task.due_at!).getTime());
      points.push(new Date(task.due_at ?? task.start_at!).getTime());
    }
    for (const milestone of milestones) {
      if (milestone.due_date) points.push(new Date(`${milestone.due_date}T00:00:00Z`).getTime());
    }
    if (!points.length) return null;
    const min = startOfDay(Math.min(...points));
    const max = startOfDay(Math.max(...points)) + DAY_MS;
    const totalDays = Math.max(1, Math.round((max - min) / DAY_MS)) + 7;
    return { start: min, totalDays };
  });

  const xOf = (iso: string) => {
    if (!range) return 0;
    return ((startOfDay(new Date(iso).getTime()) - range.start) / DAY_MS) * DAY_W;
  };
  const barLeft = (task: TaskView) => xOf(task.start_at ?? task.due_at!);
  const barWidth = (task: TaskView) => {
    if (task.start_at && task.due_at) {
      return Math.max(DAY_W, xOf(task.due_at) + DAY_W - xOf(task.start_at));
    }
    return DAY_W;
  };
  const chartWidth = $derived((range?.totalDays ?? 1) * DAY_W);
  const chartHeight = $derived(scheduled.length * ROW_H);
  const rowIndex = $derived.by(() => {
    const map = new Map<string, number>();
    scheduled.forEach((task, index) => map.set(task.task_key, index));
    return map;
  });

  // 依赖连线:blocker 条右缘 → 被阻塞任务行左缘,未完成 blocker 标红。
  const dependencyLines = $derived.by(() => {
    if (!range) return [];
    const result: { x1: number; y1: number; x2: number; y2: number; blocked: boolean }[] = [];
    for (const edge of edges) {
      const blockedRow = rowIndex.get(edge.task_key);
      const blockerRow = rowIndex.get(edge.depends_on_task_key);
      if (blockedRow === undefined || blockerRow === undefined) continue;
      const blocker = scheduled.find((task) => task.task_key === edge.depends_on_task_key)!;
      const blocked = scheduled.find((task) => task.task_key === edge.task_key)!;
      result.push({
        x1: barLeft(blocker) + barWidth(blocker),
        y1: blockerRow * ROW_H + ROW_H / 2,
        x2: barLeft(blocked),
        y2: blockedRow * ROW_H + ROW_H / 2,
        blocked: !edge.is_done
      });
    }
    return result;
  });

  const axisLabels = $derived.by(() => {
    if (!range) return [];
    const labels: { left: number; text: string }[] = [];
    for (let day = 0; day < range.totalDays; day += 1) {
      const date = new Date(range.start + day * DAY_MS);
      const dayOfMonth = date.getUTCDate();
      if (day === 0 || dayOfMonth === 1) {
        labels.push({ left: day * DAY_W, text: `${date.getUTCFullYear()}-${String(date.getUTCMonth() + 1).padStart(2, '0')}` });
      }
    }
    return labels;
  });

  // 日号刻度行:日档每天一格,周档每 7 天一格(标 M/D),月档刻度太密不显示。
  const axisDays = $derived.by(() => {
    if (!range || zoom === 'month') return [];
    const step = zoom === 'day' ? 1 : 7;
    const todayStart = startOfDay(Date.now());
    const days: { left: number; width: number; text: string; today: boolean }[] = [];
    for (let day = 0; day < range.totalDays; day += step) {
      const date = new Date(range.start + day * DAY_MS);
      days.push({
        left: day * DAY_W,
        width: step * DAY_W,
        text: zoom === 'day' ? String(date.getUTCDate()) : `${date.getUTCMonth() + 1}/${date.getUTCDate()}`,
        today: startOfDay(date.getTime()) === todayStart
      });
    }
    return days;
  });

  // 今日竖线:今天落在日期窗口内时画出。
  const todayX = $derived.by(() => {
    if (!range) return null;
    const today = startOfDay(Date.now());
    if (today < range.start || today >= range.start + range.totalDays * DAY_MS) return null;
    return ((today - range.start) / DAY_MS) * DAY_W;
  });
  const milestoneMarks = $derived(
    milestones
      .filter((milestone) => milestone.due_date)
      .map((milestone) => ({
        left: xOf(`${milestone.due_date}T00:00:00Z`) + DAY_W,
        name: milestone.name,
        reached: milestone.is_reached
      }))
  );

  const fmtShort = (iso: string) => new Date(iso).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' });
  // bar 旁直接标注起止日期,读图不必对着轴数格子。
  const dateRangeText = (task: TaskView) =>
    `${task.start_at ? fmtShort(task.start_at) : ''}${task.start_at && task.due_at ? ' – ' : ''}${task.due_at ? fmtShort(task.due_at) : ''}`;
  // 活跃周期:status != closed。至少挂一个活跃周期的任务染 info 蓝左边框,backlog 任务保持默认。
  const isInActivePeriod = (task: TaskView) => task.periods.some((p) => p.status !== 'closed');

  async function load() {
    loading = true;
    try {
      const [taskResponse, statusResponse, milestoneResponse, edgeResponse, memberResponse] = await Promise.all([
        // 时间线要画**全部**任务:以前是 `listTasks(projectKey, 1, 100)` —— 那只是第 1 页,
        // 任务超过 100 个时时间线会静默少画(且没有任何提示)。
        listAllProjectTasks(projectKey),
        listStatuses(projectKey),
        listMilestones(projectKey),
        listProjectDependencies(projectKey),
        // 行内操作(复制/删除)的权限判定需要当前用户在本项目的角色。
        listProjectMembers(projectKey)
      ]);
      tasks = taskResponse;
      statuses = statusResponse.data;
      milestones = milestoneResponse.data.items;
      edges = edgeResponse.data.items;
      members = memberResponse.data.items;
    } catch (error) {
      toastErr(error, '时间线加载失败');
    } finally {
      loading = false;
    }
  }

  // —— 行内操作(复制 / 删除):与列表、看板同一套判据 ——

  // 删除权限与后端一致:仅项目管理员(含超管)或任务创建人。
  const canDelete = (task: TaskView) => canDeleteTask(meStore.current, members, task);

  // 复制要求任务写权限(后端 copy_task → require_write_role,Member+);
  // 与「删除」的判据分开 —— 镜像 domain/permissions.rs 的 require_task_write。
  const canWrite = $derived(canWriteTask(meStore.current, members));

  function taskActions(task: TaskView) {
    return [
      ...(canWrite ? [{ value: 'duplicate', label: '复制' }] : []),
      ...(canDelete(task) ? [{ value: 'delete', label: '删除', danger: true }] : [])
    ];
  }

  async function pickAction(task: TaskView, action: string) {
    if (action === 'duplicate') await duplicateTask(task);
    else if (action === 'delete') await removeTask(task);
  }

  // 行内 ⋮ 是 <a> 的 DOM 后代:命中操作区就拦下 <a> 的默认激活,免得顺手跳详情页。
  function guardLink(event: MouseEvent) {
    if ((event.target as Element | null)?.closest('.row-actions')) event.preventDefault();
  }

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
      await deleteTask(task.task_key, '用户从时间线删除任务');
      await load();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务删除失败');
    } finally {
      busyKey = null;
    }
  }

  // 复制后重拉:新任务按排期落进甘特,未排期的进「未排期任务」折叠区。
  async function duplicateTask(task: TaskView) {
    if (busyKey) return;
    busyKey = task.task_key;
    try {
      const created = (await copyTask(task.task_key)).data;
      toast.success(`已复制为 ${created.task_key}`);
      await load();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务复制失败');
    } finally {
      busyKey = null;
    }
  }

  bindReload(() => void load());
</script>

<TaskPageHead
  {projectKey}
  {stats}
  {viewSwitch}
  oncreate={() => (createOpen = true)}
  onchanged={() => void load()}
/>

<!-- ⚠️ `{#key}` 必留：弹窗的 `loaded` 只在**首次打开**拉一次下拉，而本视图在 `[projectKey]`
     路由下会被 SvelteKit 复用 ⇒ 换项目不重建就会拿到上一个项目的周期 / 成员。 -->
{#key projectKey}
  <TaskCreateModal
    {projectKey}
    open={createOpen}
    initialMode={guideMode ? 'chain' : undefined}
    onClose={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); }}
    onCreated={() => { createOpen = false; guideMode = false; chainGuide.dismiss(); void load(); }}
  />
{/key}

{#if loading}
  <LoadingState label="正在加载时间线…" />
{:else if range && scheduled.length}
  <section class="workspace-card gantt">
    <div class="gantt-toolbar">
      <div class="segmented" role="tablist" aria-label="时间粒度">
        <button type="button" role="tab" aria-selected={zoom === 'day'} class:active={zoom === 'day'} onclick={() => (zoom = 'day')}>日</button>
        <button type="button" role="tab" aria-selected={zoom === 'week'} class:active={zoom === 'week'} onclick={() => (zoom = 'week')}>周</button>
        <button type="button" role="tab" aria-selected={zoom === 'month'} class:active={zoom === 'month'} onclick={() => (zoom = 'month')}>月</button>
      </div>
    </div>
    <div class="gantt-scroll">
      <div class="gantt-inner" style="width: {LABEL_W + chartWidth}px">
        <div class="axis-row" style="width: {chartWidth}px; margin-left: {LABEL_W}px">
          <div class="axis-months">
            {#each axisLabels as label (label.left)}
              <span style="left: {label.left}px">{label.text}</span>
            {/each}
          </div>
          {#if axisDays.length}
            <div class="axis-days">
              {#each axisDays as day (day.left)}
                <span class:today={day.today} style="left: {day.left}px; width: {day.width}px">{day.text}</span>
              {/each}
            </div>
          {/if}
        </div>
        <div class="gantt-body">
          <div class="label-col" style="width: {LABEL_W}px">
            {#each scheduled as task (task.id)}
              <a class="row-label" href={`/tasks/${task.task_key}`} style="height: {ROW_H}px" onclick={guardLink}>
                <code>{task.task_key}</code>
                <span title={task.title}>{task.title}</span>
                {#if canWrite || canDelete(task)}
                  <span class="row-actions">
                    <ActionMenu
                      actions={taskActions(task)}
                      ariaLabel={`任务 ${task.task_key} 的操作`}
                      panelWidth={130}
                      disabled={busyKey === task.task_key}
                      onselect={(action) => void pickAction(task, action)}
                    />
                  </span>
                {/if}
              </a>
            {/each}
          </div>
          <div class="chart-col" style="width: {chartWidth}px; --day-w: {DAY_W}px">
            {#if todayX !== null}
              <div class="today-line" style="left: {todayX}px"></div>
            {/if}
            {#each milestoneMarks as mark (mark.left)}
              <div class="milestone-line" class:reached={mark.reached} style="left: {mark.left}px" title={mark.name}>
                <span>{mark.name}</span>
              </div>
            {/each}
            <svg class="dep-overlay" width={chartWidth} height={chartHeight} viewBox="0 0 {chartWidth} {chartHeight}">
              <defs>
                <marker id="dep-arrow" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto">
                  <polygon points="0 0, 7 3.5, 0 7" fill="currentColor" />
                </marker>
              </defs>
              {#each dependencyLines as line, index (index)}
                <path
                  class:line-blocked={line.blocked}
                  d="M {line.x1} {line.y1} H {(line.x1 + line.x2) / 2} V {line.y2} H {Math.max(line.x2 - 2, line.x1)}"
                  marker-end="url(#dep-arrow)"
                />
              {/each}
            </svg>
            {#each scheduled as task (task.id)}
              {@const cat = statusCategory(task)}
              <div class="chart-row" style="height: {ROW_H}px">
                <a
                  class="bar cat-{cat}"
                  class:due-only={!task.start_at && Boolean(task.due_at)}
                  class:done={isDone(task)}
                  class:overdue={isOverdue(task)}
                  class:in-period={isInActivePeriod(task)}
                  href={`/tasks/${task.task_key}`}
                  style="left: {barLeft(task)}px; width: {barWidth(task)}px"
                  title={`${task.task_key} ${dateRangeText(task)}${task.periods.length ? ' · ' + task.periods.map((p) => p.name).join(', ') : ''}`}
                >
                  <span>{task.title}</span>
                </a>
                <span class="bar-dates" style="left: {barLeft(task) + barWidth(task) + 6}px">{dateRangeText(task)}</span>
              </div>
            {/each}
          </div>
        </div>
      </div>
    </div>
    {#if unscheduled.length}
      <div class="unscheduled">
        <button
          class="unscheduled-toggle"
          type="button"
          aria-expanded={unscheduledOpen}
          onclick={() => (unscheduledOpen = !unscheduledOpen)}
        >
          <Icon name={unscheduledOpen ? 'chevron-down' : 'chevron-right'} size={13} />
          未排期任务 ({unscheduled.length})
        </button>
        {#if unscheduledOpen}
          <div class="unscheduled-list">
            {#each unscheduled as task (task.id)}
              <a href={`/tasks/${task.task_key}`} onclick={guardLink}>
                <code>{task.task_key}</code>
                <span>{task.title}</span>
                {#if canWrite || canDelete(task)}
                  <span class="row-actions">
                    <ActionMenu
                      actions={taskActions(task)}
                      ariaLabel={`任务 ${task.task_key} 的操作`}
                      panelWidth={130}
                      disabled={busyKey === task.task_key}
                      onselect={(action) => void pickAction(task, action)}
                    />
                  </span>
                {/if}
              </a>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </section>
{:else}
  <section class="workspace-card"><EmptyState title="还没有可排期的任务" icon="clipboard" /></section>
{/if}

<style>
  .gantt { padding: 0; overflow: hidden; }
  .gantt-toolbar { display: flex; justify-content: flex-end; padding: 8px 12px; border-bottom: 1px solid var(--color-border); }
  .gantt-scroll { overflow: auto; max-height: 70vh; }
  .gantt-inner { position: relative; }
  .axis-row { position: sticky; top: 0; z-index: 3; background: var(--color-surface); border-bottom: 1px solid var(--color-border); display: flex; flex-direction: column; }
  .axis-months { position: relative; height: 22px; border-bottom: 1px solid var(--color-border-weak); }
  .axis-months span { position: absolute; top: 4px; padding-left: 4px; color: var(--color-text-muted); font-size: 11px; font-family: var(--font-mono); white-space: nowrap; }
  .axis-days { position: relative; height: 22px; }
  .axis-days span { position: absolute; top: 5px; text-align: center; color: var(--color-text-muted); font-size: 10px; font-family: var(--font-mono); white-space: nowrap; }
  .axis-days span.today { color: var(--color-primary); font-weight: 600; }
  .gantt-body { display: flex; align-items: flex-start; }
  .label-col { position: sticky; left: 0; z-index: 4; background: var(--color-surface); border-right: 1px solid var(--color-border); }
  .row-label { display: grid; grid-template-columns: 84px minmax(0, 1fr) auto; align-items: center; gap: 8px; padding: 0 6px 0 14px; color: var(--color-text); text-decoration: none; font-size: 12px; }
  /* 行内操作收进 ⋮ 菜单(与任务列表行、看板卡片同一个 ActionMenu):悬停该行时显现,
     focus-within 兜住键盘用户。 */
  .row-actions { display: inline-flex; opacity: 0; transition: opacity var(--transition-fast); }
  .row-label:hover .row-actions, .unscheduled-list a:hover .row-actions,
  .row-actions:focus-within { opacity: 1; }
  .row-label:hover span { color: var(--color-primary); }
  .row-label code { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }
  .row-label span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chart-col { position: relative; --day-w: 32px; background-image: repeating-linear-gradient(to right, var(--color-border-weak) 0 1px, transparent 1px var(--day-w)); }
  .chart-row { position: relative; }
  .bar { position: absolute; top: 9px; height: 22px; display: flex; align-items: center; padding: 0 8px; border-radius: var(--radius-sm); background: var(--color-hover); color: var(--color-text); font-size: 12px; text-decoration: none; white-space: nowrap; overflow: hidden; border-left: 3px solid transparent; }
  /* bar 底色接全局 5 态状态色（StatusBadge 的 cat-* 口径）：12~15% 半透明淡染 + 状态色文字。
     背景网格线（.chart-col）不跟着变 —— 那是日历刻度，不是任务属性。 */
  .bar.cat-todo { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .bar.cat-active { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .bar.cat-review { background: color-mix(in srgb, var(--status-review) 15%, transparent); color: var(--status-review); }
  .bar.cat-done { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); }
  .bar.cat-canceled { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  /* 活跃周期只是「有没有左边框」这个维度，颜色跟随状态色，免得 todo 橙底配蓝边混色。 */
  .bar.in-period { border-left-color: currentColor; }
  .bar:hover { filter: brightness(1.05); }
  /* 过期红是独立于状态的健康度信号，优先级最高：放在 cat-* 之后盖掉状态底色。 */
  .bar.overdue { background: var(--color-danger); color: #fff; }
  .bar.due-only { width: 14px !important; padding: 0; transform: rotate(45deg) scale(0.9); border-radius: 3px; }
  .bar.due-only span { display: none; }
  .today-line { position: absolute; top: 0; bottom: 0; z-index: 1; width: 0; border-left: 1px solid var(--color-primary); opacity: 0.6; pointer-events: none; }
  .bar-dates { position: absolute; top: 50%; transform: translateY(-50%); color: var(--color-text-muted); font-size: 11px; font-family: var(--font-mono); white-space: nowrap; pointer-events: none; }
  .dep-overlay { position: absolute; top: 0; left: 0; color: var(--color-text-muted); pointer-events: none; }
  .dep-overlay path { fill: none; stroke: currentColor; stroke-width: 1.4; stroke-dasharray: 5 4; }
  .dep-overlay path.line-blocked { stroke: var(--color-danger); color: var(--color-danger); }
  .milestone-line { position: absolute; top: 0; bottom: 0; z-index: 1; width: 0; border-left: 1px dashed var(--color-warning); }
  .milestone-line.reached { border-left-color: var(--color-success); }
  .milestone-line span { position: sticky; top: 48px; display: inline-block; margin: 48px 0 0 4px; max-width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-warning); font-size: 11px; font-weight: 500; }
  .milestone-line.reached span { color: var(--color-success); }
  .unscheduled { border-top: 1px solid var(--color-border); }
  .unscheduled-toggle { display: flex; align-items: center; gap: 6px; width: 100%; padding: 10px 14px; background: none; border: 0; color: var(--color-text-secondary); font-size: 13px; font-weight: 500; cursor: pointer; text-align: left; }
  .unscheduled-toggle:hover { background: var(--color-hover); color: var(--color-text); }
  .unscheduled-list { display: grid; padding: 0 14px 12px; }
  .unscheduled-list a { display: grid; grid-template-columns: 110px minmax(0, 1fr) auto; gap: 10px; padding: 8px 0; border-top: 1px solid var(--color-border-weak); color: var(--color-text); font-size: 13px; text-decoration: none; }
  .unscheduled-list a:hover span { color: var(--color-primary); }
  .unscheduled-list code { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }
</style>
