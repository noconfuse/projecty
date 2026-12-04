<script lang="ts">
  import type { Snippet } from 'svelte';
  import { listStatuses } from '$lib/api/projects';
  import { listAllProjectTasks } from '$lib/api/tasks';
  import { listMilestones } from '$lib/api/milestones';
  import type { Milestone, ProjectStatus, TaskView } from '$lib/api/types';
  import Icon from '$lib/components/icons/Icon.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import TaskCreateModal from '$lib/features/task-create/TaskCreateModal.svelte';
  import TaskPageHead from './TaskPageHead.svelte';
  import { chainGuide } from '$lib/features/task-create/chain-guide.svelte';
  import { computeTaskStats } from '$lib/features/task-stats';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toastErr } from '$lib/features/ui/toast.svelte';

  interface Props {
    projectKey: string;
    /** 视图切换分段控件,由 tasks 外壳提供,渲染在页头 meta 行首位。 */
    viewSwitch: Snippet;
  }

  let { projectKey, viewSwitch }: Props = $props();

  const MAX_CHIPS = 3;
  const WEEKDAYS = ['一', '二', '三', '四', '五', '六', '日'];

  let tasks = $state<TaskView[]>([]);
  let statuses = $state<ProjectStatus[]>([]);
  let milestones = $state<Milestone[]>([]);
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

  const now = new Date();
  const todayKey = `${now.getFullYear()}-${now.getMonth()}-${now.getDate()}`;
  let year = $state(now.getFullYear());
  let month = $state(now.getMonth());

  const statusOf = (task: TaskView) => statuses.find((status) => status.id === task.status_id);
  const isDone = (task: TaskView) => statusOf(task)?.category === 'done';
  const isOverdue = (task: TaskView) => Boolean(task.due_at && !isDone(task) && new Date(task.due_at) < new Date());

  // 任务落格日期与看板卡片一致(本地时区):优先截止日,无截止但有开始的落开始日。
  const dayKeyOf = (task: TaskView) => {
    const iso = task.due_at ?? task.start_at;
    if (!iso) return null;
    const date = new Date(iso);
    return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
  };
  // 里程碑 due_date 为 YYYY-MM-DD,按本地日历日解析。
  const milestoneKeyOf = (milestone: Milestone) => {
    if (!milestone.due_date) return null;
    const [y, m, d] = milestone.due_date.split('-').map(Number);
    return `${y}-${m - 1}-${d}`;
  };

  // 月历网格:周一起始,固定 6 行 42 格,相邻月份补齐并弱化。
  const cells = $derived.by(() => {
    const first = new Date(year, month, 1);
    const offset = (first.getDay() + 6) % 7;
    const start = new Date(year, month, 1 - offset);
    const result: { key: string; day: number; inMonth: boolean }[] = [];
    for (let index = 0; index < 42; index += 1) {
      const date = new Date(start.getFullYear(), start.getMonth(), start.getDate() + index);
      result.push({
        key: `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`,
        day: date.getDate(),
        inMonth: date.getMonth() === month
      });
    }
    return result;
  });

  const tasksByDay = $derived.by(() => {
    const map = new Map<string, TaskView[]>();
    for (const task of tasks) {
      const key = dayKeyOf(task);
      if (!key) continue;
      const bucket = map.get(key) ?? [];
      bucket.push(task);
      map.set(key, bucket);
    }
    return map;
  });
  const milestonesByDay = $derived.by(() => {
    const map = new Map<string, Milestone[]>();
    for (const milestone of milestones) {
      const key = milestoneKeyOf(milestone);
      if (!key) continue;
      const bucket = map.get(key) ?? [];
      bucket.push(milestone);
      map.set(key, bucket);
    }
    return map;
  });

  const stats = $derived(computeTaskStats(tasks, statuses));

  function shiftMonth(delta: number) {
    const next = new Date(year, month + delta, 1);
    year = next.getFullYear();
    month = next.getMonth();
  }
  function goToday() {
    year = now.getFullYear();
    month = now.getMonth();
  }

  async function load() {
    loading = true;
    try {
      const [taskResponse, statusResponse, milestoneResponse] = await Promise.all([
        // 日历要摆**全部**任务:以前是 `listTasks(projectKey, 1, 100)` —— 那只是第 1 页,
        // 任务超过 100 个时日历格子会静默少画(且没有任何提示)。
        listAllProjectTasks(projectKey),
        listStatuses(projectKey),
        listMilestones(projectKey)
      ]);
      tasks = taskResponse;
      statuses = statusResponse.data;
      milestones = milestoneResponse.data.items;
    } catch (error) {
      toastErr(error, '日历加载失败');
    } finally {
      loading = false;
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
  <LoadingState label="正在加载日历…" />
{:else}
  <section class="workspace-card cal">
    <div class="cal-toolbar">
      <h2 class="cal-title">{year} 年 {month + 1} 月</h2>
      <div class="cal-nav">
        <button class="btn btn-muted btn-sm" type="button" onclick={goToday}>今天</button>
        <button class="btn btn-muted btn-sm nav-btn" type="button" aria-label="上一月" onclick={() => shiftMonth(-1)}>
          <Icon name="chevron-left" size={14} />
        </button>
        <button class="btn btn-muted btn-sm nav-btn" type="button" aria-label="下一月" onclick={() => shiftMonth(1)}>
          <Icon name="chevron-right" size={14} />
        </button>
      </div>
    </div>
    <div class="cal-grid">
      {#each WEEKDAYS as weekday (weekday)}
        <div class="weekday">周{weekday}</div>
      {/each}
      {#each cells as cell (cell.key)}
        {@const dayTasks = tasksByDay.get(cell.key) ?? []}
        {@const dayMilestones = milestonesByDay.get(cell.key) ?? []}
        <div class="cell" class:dim={!cell.inMonth} class:today={cell.key === todayKey}>
          <div class="day-num"><span>{cell.day}</span></div>
          {#each dayMilestones as milestone (milestone.id)}
            <span class="ms" class:reached={milestone.is_reached} title={`里程碑 · ${milestone.name}`}>◆ {milestone.name}</span>
          {/each}
          {#each dayTasks.slice(0, MAX_CHIPS) as task (task.id)}
            <a
              class="chip"
              class:done={isDone(task)}
              class:overdue={isOverdue(task)}
              href={`/tasks/${task.task_key}`}
              title={`${task.task_key} ${task.title}`}
            >{task.title}</a>
          {/each}
          {#if dayTasks.length > MAX_CHIPS}
            <span class="more">还有 {dayTasks.length - MAX_CHIPS} 项…</span>
          {/if}
        </div>
      {/each}
    </div>
  </section>
{/if}

<style>
  .cal { padding: 0; overflow: hidden; }
  .cal-toolbar { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 10px 14px; border-bottom: 1px solid var(--color-border); }
  .cal-title { margin: 0; font-size: 14px; font-weight: 600; }
  .cal-nav { display: flex; align-items: center; gap: 6px; }
  .cal-nav .nav-btn { padding: 0 8px; }
  .cal-grid { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: 1px; background: var(--color-border-weak); }
  .weekday { padding: 6px 10px; background: var(--color-surface); color: var(--color-text-muted); font-size: 12px; }
  .cell { min-height: 100px; padding: 5px 6px 7px; background: var(--color-surface); display: flex; flex-direction: column; gap: 3px; }
  .cell.dim { background: var(--color-hover); }
  .cell.dim .chip, .cell.dim .ms { opacity: 0.6; }
  .day-num { display: flex; justify-content: flex-end; font-size: 12px; color: var(--color-text-muted); }
  .day-num span { min-width: 20px; height: 20px; display: inline-flex; align-items: center; justify-content: center; border-radius: 999px; }
  .cell.today .day-num span { background: var(--color-primary); color: var(--color-on-primary); font-weight: 600; }
  .ms { font-size: 11px; font-weight: 500; color: var(--color-warning); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ms.reached { color: var(--color-success); }
  .chip { display: block; padding: 2px 6px; border-radius: var(--radius-sm); background: var(--color-primary-soft); color: var(--color-primary-strong); font-size: 12px; text-decoration: none; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .chip:hover { filter: brightness(1.05); }
  .chip.done { background: var(--color-hover); color: var(--color-text-muted); }
  .chip.overdue { background: var(--color-danger); color: #fff; }
  .more { padding: 0 6px; color: var(--color-text-muted); font-size: 11px; }
</style>
