<script lang="ts">
  import { onMount } from 'svelte';
  import Avatar from '$lib/components/Avatar.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import DependencyBadge, { buildDependencyRefs, type DependencyRefs } from '$lib/components/DependencyBadge.svelte';
  import { listProjects } from '$lib/api/projects';
  import { listMyTasks, listProjectDependencies, type MyTaskScope } from '$lib/api/tasks';
  import { getOverview, getOverviewEfficiency } from '$lib/api/stats';
  import type { Overview, OverviewEfficiency, ProjectView, TaskListItem } from '$lib/api/types';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { toastErr } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import CreateProjectModal from '$lib/components/CreateProjectModal.svelte';
  import GettingStarted from '$lib/components/GettingStarted.svelte';

  type Scope = Extract<MyTaskScope, 'assignee' | 'reviewer' | 'reporter'>;

  const scopes: { value: Scope; label: string }[] = [
    { value: 'assignee', label: '我负责的' },
    { value: 'reviewer', label: '我评审的' },
    { value: 'reporter', label: '我创建的' }
  ];

  let projects = $state<ProjectView[]>([]);
  let projectCount = $state(0);
  let projectCountLabel = $state('0');
  let weekHours = $state('0');
  let overviewEff = $state<OverviewEfficiency | null>(null);
  let scope = $state<Scope>('assignee');
  let scoped = $state<TaskListItem[]>([]);
  let depRefs = $state<DependencyRefs>({ blockedBy: new Map(), blocks: new Map() });
  let totals = $state<Record<Scope, number>>({ assignee: 0, reviewer: 0, reporter: 0 });
  let overdueTotal = $state(0);
  let dueSoonTotal = $state(0);
  let listLoading = $state(true);
  let loading = $state(true);

  const weekdays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
  const today = new Date();
  const todayLabel = `${today.getMonth() + 1}月${today.getDate()}日 ${weekdays[today.getDay()]}`;

  const isOverdue = (task: TaskListItem) => Boolean(task.due_at && task.status_category !== 'done' && new Date(task.due_at) < new Date());
  const dueLabel = (task: TaskListItem) =>
    task.due_at ? new Date(task.due_at).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' }) : '';

  // 跨项目效能总览派生:项目排行(完成率条/逾期/本周完成) + 成员负载(跨项目合计) + 全局交付趋势
  const rankRows = $derived.by(() =>
    (overviewEff?.project_ranks ?? []).map((r) => ({ ...r, ratePct: Math.max(2, Math.min(100, r.completion_rate)) }))
  );
  const effMemberLoad = $derived.by(() => {
    const list = overviewEff?.member_load ?? [];
    const maxOpen = Math.max(...list.map((m) => m.open), 1);
    return list
      .map((m) => ({ ...m, openPct: Math.max(2, (m.open / maxOpen) * 100), actShare: m.open > 0 ? (m.in_progress / m.open) * 100 : 0 }))
      .slice(0, 8);
  });
  const effTrend = $derived.by(() => {
    const list = overviewEff?.delivery_trend ?? [];
    const max = Math.max(...list.map((t) => Math.max(t.created, t.done)), 1);
    return list.map((t) => ({
      ...t,
      label: t.week_start.slice(5),
      createdPct: Math.max(t.created > 0 ? 4 : 0, (t.created / max) * 100),
      donePct: Math.max(t.done > 0 ? 4 : 0, (t.done / max) * 100),
    }));
  });

  // 跨项目列表没有全量任务索引,徽标 hover 清单靠边表自给(边表带双端标题/完成状态);
  // 边表拉取失败只影响 hover,不影响列表本身。
  async function loadDepRefs() {
    try {
      const projectKeys = [...new Set(scoped.map((item) => item.project_key))];
      const edgeLists = await Promise.all(projectKeys.map((pk) => listProjectDependencies(pk)));
      depRefs = buildDependencyRefs(edgeLists.flatMap((res) => res.data.items));
    } catch {
      depRefs = { blockedBy: new Map(), blocks: new Map() };
    }
  }

  async function loadScope(next: Scope) {
    listLoading = true;
    try {
      const response = await listMyTasks(next, 1, 10);
      scoped = response.data.items;
      void loadDepRefs();
    } catch (error) {
      toastErr(error, '任务加载失败');
    } finally {
      listLoading = false;
    }
  }

  function switchScope(next: Scope) {
    if (next === scope) return;
    scope = next;
    void loadScope(next);
  }

  // 快捷入口与项目列表页/顶栏共用同一套弹窗:两者都监听 window 事件,
  // 这里只做事件派发,不另开路由(曾经的 /projects/new、/search 都是死链)。
  function openCreateProject() { window.dispatchEvent(new CustomEvent('create-project:open')); }
  function openSearchPalette() { window.dispatchEvent(new CustomEvent('search-palette:open')); }

  onMount(async () => {
    try {
      const [projectResponse, assignedResponse, reviewingResponse, reporterResponse, overviewRes, effRes] = await Promise.all([
        listProjects(1, 6),
        listMyTasks('assignee', 1, 10),
        listMyTasks('reviewer', 1, 1),
        listMyTasks('reporter', 1, 1),
        getOverview().catch(() => null),
        // 效能总览是管理者视角(跨项目排行/成员负载对比),仅管理员拉取
        meStore.isAdmin ? getOverviewEfficiency().catch(() => null) : Promise.resolve(null)
      ]);
      projects = projectResponse.data.items;
      overviewEff = effRes?.data ?? null;
      // 优先用后端 overview 的 project_count,没有则用列表 has_more 近似
      if (overviewRes) {
        const ov: Overview = overviewRes.data;
        projectCount = ov.project_count;
        projectCountLabel = String(ov.project_count);
        overdueTotal = ov.my_task_overdue;
        dueSoonTotal = ov.my_task_due_soon;
        weekHours = ov.week_hours;
      } else {
        projectCount = projectResponse.data.items.length;
        projectCountLabel = projectResponse.data.has_more ? `${projectResponse.data.items.length}+` : `${projectResponse.data.items.length}`;
      }
      scoped = assignedResponse.data.items;
      void loadDepRefs();
      totals = { assignee: assignedResponse.data.total, reviewer: reviewingResponse.data.total, reporter: reporterResponse.data.total };
    } catch (error) {
      toastErr(error, '工作台加载失败');
    } finally {
      loading = false;
      listLoading = false;
    }
  });
</script>

{#if loading}
  <LoadingState label="正在加载工作台…" />
{:else}
  <PageHeader title="工作台" description={`你好，${meStore.current?.display_name ?? '同学'} · ${todayLabel} · ${projectCountLabel} 个近期项目`} />

  <GettingStarted {projectCount} firstProject={projects[0] ?? null} />

  <div class="layout">
    <main>
      <section class="my-tasks" class:empty={scoped.length === 0}>
        <div class="block-head">
          <h2>我的任务</h2>
          <div class="segmented" role="tablist" aria-label="任务范围">
            {#each scopes as item (item.value)}
              <button
                class:active={scope === item.value}
                role="tab"
                aria-selected={scope === item.value}
                type="button"
                onclick={() => switchScope(item.value)}
              >
                {item.label} <span class="n">{totals[item.value]}</span>
              </button>
            {/each}
          </div>
          <span class="spacer"></span>
          <a class="more" href={`/tasks?scope=${scope}`}>查看全部 →</a>
        </div>
        {#if listLoading}
          <p class="block-hint">正在加载…</p>
        {:else}
          <div class="task-rows">
            {#each scoped as task (task.id)}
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
                {#if task.due_at}
                  <span class="due" class:danger={isOverdue(task)}>{dueLabel(task)} 截止</span>
                {:else}
                  <span class="due"></span>
                {/if}
              </a>
            {:else}
              <EmptyState title="这里还没有任务" icon="clipboard" size="md" />
            {/each}
          </div>
        {/if}
      </section>

      <section class="recent-projects">
        <div class="block-head">
          <h2>近期项目</h2>
          <span class="spacer"></span>
          <a class="more" href="/projects">全部项目 →</a>
        </div>
        <div class="project-grid">
          {#each projects as project (project.id)}
            <a class="project-card" href={`/projects/${project.project_key}`}>
              <span class="project-top">
                <code>{project.project_key}</code>
                <StatusBadge name={project.archived_at ? '已归档' : '活跃'} category={project.archived_at ? 'todo' : 'active'} />
              </span>
              <strong>{project.name}</strong>
              <span class="project-enter">进入 →</span>
            </a>
          {:else}
            {#if meStore.isAdmin}
              <EmptyState
                title="从第一个项目开始搭建"
                icon="folder"
                size="md"
                actionLabel="新建项目"
                onAction={openCreateProject}
              />
            {:else}
              <EmptyState
                title="你还没有加入任何项目"
                icon="folder"
                size="md"
                actionLabel="新建项目"
                onAction={openCreateProject}
              />
            {/if}
          {/each}
        </div>
      </section>

      {#if overviewEff && (rankRows.length > 0 || effMemberLoad.length > 0)}
        <section class="eff-overview">
          <div class="block-head">
            <h2>效能总览</h2>
            <span class="spacer"></span>
            <span class="more muted">跨全部可见项目</span>
          </div>
          <div class="eff-grid">
            <div class="eff-card">
              <h3 class="eff-head">项目排行 <span class="muted">完成率 · 逾期 · 本周完成</span></h3>
              {#if rankRows.length > 0}
                <div class="rank-rows">
                  {#each rankRows as r (r.project_id)}
                    <a class="rank-row" href={`/projects/${r.project_key}`} title="{r.project_name}：完成 {r.done_count}/{r.task_total} · 逾期 {r.overdue} · 本周完成 {r.week_done}">
                      <span class="rank-name"><code>{r.project_key}</code><span class="ellipsis">{r.project_name}</span></span>
                      <span class="rank-bar"><i style={`width: ${r.ratePct}%`}></i></span>
                      <span class="rank-pct">{Math.round(r.completion_rate)}%</span>
                      {#if r.overdue > 0}<span class="overdue-badge">{r.overdue} 逾期</span>{:else}<span class="rank-week">周完成 {r.week_done}</span>{/if}
                    </a>
                  {/each}
                </div>
              {:else}
                <p class="muted">暂无项目数据</p>
              {/if}
            </div>
            <div class="eff-card">
              <h3 class="eff-head">成员负载 <span class="muted">跨项目合计</span></h3>
              <div class="load-rows">
                {#each effMemberLoad as m (m.user_id)}
                  <div class="load-row" title="{m.name}：进行中 {m.in_progress} · 未完成 {m.open}{m.overdue ? ` · 逾期 ${m.overdue}` : ''}">
                    <span class="load-name">{m.name}</span>
                    <span class="load-bar" style={`width: ${m.openPct}%`}><i style={`width: ${m.actShare}%`}></i></span>
                    {#if m.overdue > 0}<span class="overdue-badge">{m.overdue} 逾期</span>{:else}<span class="load-nums">{m.in_progress}/{m.open}</span>{/if}
                  </div>
                {:else}
                  <p class="muted">暂无成员任务数据</p>
                {/each}
              </div>
            </div>
            <div class="eff-card">
              <h3 class="eff-head">交付趋势 <span class="muted">近 12 周</span></h3>
              <div class="trend-legend">
                <span class="trend-legend-item"><i class="sw created"></i>新增</span>
                <span class="trend-legend-item"><i class="sw done"></i>完成</span>
              </div>
              <div class="trend-chart">
                {#each effTrend as t (t.week_start)}
                  <div class="trend-bar" title="{t.label}：新增 {t.created} · 完成 {t.done}">
                    <div class="trend-bars"><i class="created" style={`height: ${t.createdPct}%`}></i><i class="done" style={`height: ${t.donePct}%`}></i></div>
                    <span class="trend-label">{t.label}</span>
                  </div>
                {/each}
              </div>
            </div>
          </div>
        </section>
      {/if}
    </main>

    <aside>
      <div class="workspace-card panel">
        <div class="block-head">
          <h2>任务统计</h2>
        </div>
        <a class="stat-row" href="/tasks?scope=assignee&overdue=1">
          <i class="stat-dot danger"></i>
          已逾期
          <strong class="num danger">{overdueTotal}</strong>
        </a>
        <a class="stat-row" href="/tasks?scope=assignee&due_soon=1">
          <i class="stat-dot warn"></i>
          7 天内到期
          <strong class="num warn">{dueSoonTotal}</strong>
        </a>
        <a class="stat-row" href="/tasks?scope=reviewer">
          <i class="stat-dot"></i>
          待我评审
          <strong class="num">{totals.reviewer}</strong>
        </a>
        <a class="stat-row" href="/tasks?scope=reporter">
          <i class="stat-dot"></i>
          我创建的
          <strong class="num">{totals.reporter}</strong>
        </a>
      </div>
      <div class="workspace-card panel">
        <div class="block-head">
          <h2>快捷入口</h2>
        </div>
        <div class="quick-links">
          <button class="btn btn-secondary" type="button" onclick={openCreateProject}>＋ 新建项目</button>
          <button class="btn btn-secondary" type="button" onclick={openSearchPalette}>去全局搜索</button>
        </div>
      </div>
    </aside>
  </div>
{/if}

<!-- 挂载在 loading 分支之外:工作台加载中弹窗就已经在监听打开事件 -->
<CreateProjectModal />

<style>
  .layout { display: grid; grid-template-columns: minmax(0, 1fr) 280px; gap: 16px; align-items: start; }

  .my-tasks { padding: 4px 0; margin-bottom: 22px; height: 360px; overflow: hidden; display: flex; flex-direction: column; }
  /* 空状态:取消固定高度,让面板贴合空提示高度,不再撑满 */
  .my-tasks.empty { height: auto; }
  .my-tasks .block-head { flex-shrink: 0; background: var(--color-bg); padding: 0 0 6px; margin-bottom: 6px; z-index: 1; }
  .my-tasks .block-head h2 { font-size: 15px; font-weight: 600; color: var(--color-text); letter-spacing: 0; }
  .task-rows { flex: 1; min-height: 0; overflow-y: auto; align-content: start; }
  .my-tasks .task-row { margin: 0; }
  .my-tasks :global(.empty-state) { border: 0; padding: 0; place-self: center; color: var(--color-text-muted); opacity: 0.7; }
  .my-tasks :global(.empty-state strong) { color: var(--color-text-muted); font-weight: 400; }
  .my-tasks :global(.empty-state .icon) { opacity: 0.4; }

  .block-head { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; flex-wrap: wrap; }
  .block-head h2 { margin: 0; font-size: 13px; font-weight: 600; color: var(--color-text-secondary); letter-spacing: 0.02em; }
  .block-head .spacer { flex: 1; }
  .block-head .more { font-size: 12px; color: var(--color-text-muted); }
  .block-head .more:hover { color: var(--color-primary); }

  .task-row { display: grid; grid-template-columns: 100px minmax(0, 1fr) auto auto; align-items: center; gap: 12px; padding: 9px 8px; margin: 0 -8px; border-radius: var(--radius-sm); color: var(--color-text); text-decoration: none; font-size: 13px; }
  .task-row:hover { background: var(--color-hover); }
  .task-key { color: var(--color-text-muted); font-family: var(--font-mono); font-size: 12px; }
  .task-row:hover .task-key { color: var(--color-primary-strong); }
  .task-title { min-width: 0; display: flex; align-items: center; gap: 8px; font-weight: 500; }
  .title-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .due { color: var(--color-text-muted); font-size: 12px; min-width: 70px; text-align: right; }
  .due.danger { color: var(--color-danger); font-weight: 500; }

  .recent-projects { margin-top: 22px; border-top: 1px solid var(--color-border-weak); padding-top: 22px; }
  .project-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 12px; }
  .project-card { display: grid; gap: 6px; padding: 14px; border: 1px solid var(--color-border); border-radius: var(--radius-md); background: var(--color-surface); color: var(--color-text); text-decoration: none; transition: border-color var(--transition-fast); }
  .project-card:hover { border-color: var(--color-border-strong); }
  .project-top { display: flex; align-items: center; gap: 8px; }
  .project-top code { color: var(--color-primary-strong); font-family: var(--font-mono); font-size: 12px; }
  .project-top :global(.status-badge) { margin-left: auto; }
  .project-card strong { font-size: 14px; font-weight: 500; }
  .project-enter { font-size: 12px; color: var(--color-text-muted); }
  .project-card:hover .project-enter { color: var(--color-primary); }

  /* panel = workspace-card 已管外观 */
  .panel + .panel { margin-top: 16px; }
  .stat-row { display: flex; align-items: center; gap: 10px; padding: 10px 14px; font-size: 13px; color: var(--color-text-secondary); text-decoration: none; transition: background-color var(--transition-fast); }
  .stat-row:hover { background: var(--color-hover); }
  .stat-row + .stat-row { border-top: 1px solid var(--color-border-weak); }
  .stat-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--color-text-muted); flex: none; }
  .stat-dot.danger { background: var(--color-danger); }
  .stat-dot.warn { background: var(--color-warning); }
  .stat-row .num { margin-left: auto; font-size: 18px; font-family: var(--font-mono); color: var(--color-text-secondary); }
  .stat-row .num.danger { color: var(--color-danger); }
  .stat-row .num.warn { color: var(--color-warning); }

  .quick-links { display: grid; gap: 8px; padding: 12px 14px; }

  /* 效能总览:项目排行 + 成员负载 + 交付趋势 */
  .eff-overview { padding: 4px 0 10px; margin-top: 26px; }
  .eff-overview .block-head h2 { font-size: 15px; font-weight: 600; color: var(--color-text); letter-spacing: 0; }
  .eff-overview .muted { color: var(--color-text-muted); font-weight: 400; }
  .eff-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 12px; }
  .eff-card { border: 1px solid var(--color-border); border-radius: var(--radius-md); padding: 12px 14px; background: var(--color-surface); }
  .eff-head { margin: 0 0 10px; font-size: 12.5px; font-weight: 600; color: var(--color-text); }
  .eff-head .muted { font-size: 12px; }
  /* 项目排行 */
  .rank-rows { display: grid; gap: 2px; }
  .rank-row { display: grid; grid-template-columns: minmax(96px, 1fr) minmax(70px, 0.8fr) 38px auto; align-items: center; gap: 8px; padding: 6px 4px; border-radius: var(--radius-sm); color: var(--color-text-secondary); text-decoration: none; font-size: 12.5px; }
  .rank-row:hover { background: var(--color-hover); }
  .rank-name { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .rank-name code { flex: none; color: var(--color-primary-strong); font-family: var(--font-mono); font-size: 11px; }
  .rank-name .ellipsis { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .rank-bar { height: 8px; border-radius: 999px; background: var(--color-surface-sunken); overflow: hidden; }
  .rank-bar i { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); }
  .rank-pct { text-align: right; font-family: var(--font-mono); font-size: 11.5px; color: var(--color-text); }
  .rank-week { font-size: 11.5px; color: var(--color-text-muted); white-space: nowrap; }
  /* 成员负载(与项目页同款) */
  .load-rows { display: grid; gap: 8px; }
  .load-row { display: grid; grid-template-columns: minmax(64px, 1fr) minmax(100px, 1.6fr) auto; align-items: center; gap: 10px; }
  .load-name { font-size: 12.5px; color: var(--color-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .load-bar { position: relative; display: block; height: 14px; border-radius: 999px; background: color-mix(in srgb, var(--color-primary) 22%, transparent); overflow: hidden; }
  .load-bar i { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); }
  .load-nums { font-size: 12px; color: var(--color-text-muted); font-family: var(--font-mono); white-space: nowrap; }
  .overdue-badge { font-size: 11px; padding: 1px 8px; border-radius: 999px; color: var(--color-danger); background: color-mix(in srgb, var(--color-danger) 12%, transparent); white-space: nowrap; }
  /* 交付趋势 */
  .trend-chart { display: flex; align-items: flex-end; gap: 3px; height: 130px; border-bottom: 1px solid var(--color-border); }
  .trend-bar { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; gap: 5px; height: 100%; }
  .trend-bars { flex: 1; width: 100%; display: flex; align-items: flex-end; justify-content: center; gap: 2px; }
  .trend-bars i { display: block; width: 34%; max-width: 11px; min-height: 0; border-radius: 3px 3px 0 0; }
  /* 图例色块与柱子颜色合并选择器,保持单一来源 */
  .trend-legend { display: flex; align-items: center; gap: 14px; margin: 0 0 8px 2px; }
  .trend-legend-item { display: inline-flex; align-items: center; gap: 5px; font-size: 11.5px; color: var(--color-text-muted); }
  .trend-legend .sw { display: inline-block; width: 10px; height: 10px; border-radius: 3px; }
  .trend-bars .created, .trend-legend .sw.created { background: color-mix(in srgb, var(--color-primary) 32%, transparent); }
  .trend-bars .done, .trend-legend .sw.done { background: var(--color-primary); }
  .trend-label { flex: none; font-size: 10px; color: var(--color-text-muted); white-space: nowrap; transform: rotate(-45deg); transform-origin: top left; margin-left: 8px; }

  @media (max-width: 900px) { .layout { grid-template-columns: 1fr; } }
  @media (max-width: 640px) { .task-row { grid-template-columns: minmax(0, 1fr) auto; row-gap: 4px; } .task-key { grid-column: 1; } }
</style>
