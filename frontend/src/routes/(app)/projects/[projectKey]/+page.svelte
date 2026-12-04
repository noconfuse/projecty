<script lang="ts">
  import { page } from '$app/state';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { getProject, listStatuses } from '$lib/api/projects';
  import { listAllProjectTasks, listProjectDependencies } from '$lib/api/tasks';
  import { getProjectSummary, getPeriodSummary } from '$lib/api/stats';
  import { listPeriods } from '$lib/api/periods';
  import { listMilestones } from '$lib/api/milestones';
  import type { LabelView, ProjectDependencyEdge, ProjectStatus, ProjectSummary, ProjectView, TaskView, PeriodSummary, Period, Milestone } from '$lib/api/types';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import ChainGraph from '$lib/components/ChainGraph.svelte';

  // UI 切换：'all' = 全局概览，某个 periodId = 聚焦该周期
  const PERIOD_ALL = 'all';
  type PeriodScope = typeof PERIOD_ALL | string;
  let selectedPeriod = $state<PeriodScope>(PERIOD_ALL);

  let project = $state<ProjectView | null>(null);
  let statuses = $state<ProjectStatus[]>([]);
  let allTasks = $state<TaskView[]>([]);
  let summary = $state<ProjectSummary | null>(null);
  let periods = $state<Period[]>([]);
  let milestones = $state<Milestone[]>([]);
  let periodSummary = $state<PeriodSummary | null>(null);
  // 全项目依赖边:阶段链区块(迷你树)做链内拓扑分层的输入。
  let projectEdges = $state<ProjectDependencyEdge[]>([]);
  let loading = $state(true);
  const projectKey = $derived(String(page.params.projectKey ?? ''));
  const dateFormatter = new Intl.DateTimeFormat('zh-CN', { month: 'numeric', day: 'numeric' });
  const statusOf = (task: TaskView) => statuses.find((status) => status.id === task.status_id);
  const categoryOf = (task: TaskView) => statusOf(task)?.category ?? 'todo';
  const toMillis = (value: string | null | undefined) => {
    if (!value) return null;
    const millis = new Date(value).getTime();
    return Number.isNaN(millis) ? null : millis;
  };
  const formatDate = (millis: number) => dateFormatter.format(new Date(millis));

  type ScheduleRow = { task: TaskView; left: number; width: number; hasStart: boolean; hasEnd: boolean; category: string };

  // 项目首页的健康度 / 排期统计要**全部**任务,所以翻到 `has_more` 为 false。
  // 这段循环原本手写在本文件里(写法是对的),2026-10-04 收口到
  // `lib/api/tasks.ts` 的 `listAllProjectTasks` —— 免得每个页面各写一份、
  // 各自忘了读 `has_more`(时间线 / 日历 / 父任务下拉就是这么漏的)。
  const loadAllTasks = () => listAllProjectTasks(projectKey);

  async function load() {
    loading = true;
    try {
      const [projectResponse, statusResponse, allRes, summaryRes, periodRes, milestoneRes, edgesRes] = await Promise.all([
        getProject(projectKey),
        listStatuses(projectKey),
        loadAllTasks(),
        getProjectSummary(projectKey).catch(() => null),
        listPeriods(projectKey).catch(() => ({ data: { items: [] as Period[] } })),
        listMilestones(projectKey).catch(() => ({ data: { items: [] as Milestone[] } })),
        listProjectDependencies(projectKey).catch(() => ({ data: { items: [] as ProjectDependencyEdge[] } })),
      ]);
      project = projectResponse.data;
      statuses = statusResponse.data;
      allTasks = allRes;
      summary = summaryRes?.data ?? null;
      periods = periodRes.data.items;
      milestones = milestoneRes.data.items;
      projectEdges = edgesRes.data.items;
      // 如果项目有 active 周期，默认聚焦它；否则默认全局
      if (project?.current_period) {
        selectedPeriod = project.current_period.id;
        await refreshPeriodSummary();
      }
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '项目加载失败');
    } finally {
      loading = false;
    }
  }

  // 切换周期视角：重新拉 periodSummary（后端实时算）
  async function refreshPeriodSummary() {
    if (selectedPeriod === PERIOD_ALL) {
      periodSummary = null;
      return;
    }
    try {
      const res = await getPeriodSummary(projectKey, selectedPeriod);
      periodSummary = res.data;
    } catch {
      periodSummary = null;
    }
  }

  function onPeriodSelect(id: string) {
    selectedPeriod = id;
    void refreshPeriodSummary();
  }

  // 周期下拉选项："全部" + 全部周期（按状态排序：active/planned 在上）
  // category 透传周期状态,trigger/option snippet 用它渲染状态 chip。
  const PERIOD_STATUS_LABEL: Record<string, string> = { active: '进行中', planned: '未开始', closed: '已关闭' };
  const periodOptions = $derived.by(() => {
    const sorted = [...periods].sort((a, b) => {
      const rank = (s: string) => s === 'active' ? 0 : s === 'planned' ? 1 : 2;
      return rank(a.status) - rank(b.status);
    });
    return [
      { value: PERIOD_ALL, label: '全部任务（全局概览）' },
      ...sorted.map((p) => ({ value: p.id, label: p.name, category: p.status })),
    ];
  });

  // 里程碑状态字典（周期和里程碑是两套值域）
  const MS_LABEL: Record<string, string> = { reached: '已达成', no_tasks: '待关联任务', on_track: '正常', at_risk: '有风险', delayed: '已延误', no_due_date: '无截止' };
  const MS_CLASS: Record<string, string> = { reached: 'ms-done', no_tasks: 'ms-none', on_track: 'ms-ok', at_risk: 'ms-risk', delayed: 'ms-delayed', no_due_date: 'ms-none' };

  // 里程碑按选中周期过滤：选中周期时用日期范围匹配；全局时显示全部
  const effectiveMilestones = $derived.by(() => {
    if (!isPeriodScope) return { dated: milestones, undated: [] as Milestone[] };
    const p = periods.find((pp) => pp.id === selectedPeriod);
    if (!p) return { dated: milestones, undated: [] as Milestone[] };
    const dated: Milestone[] = [];
    const undated: Milestone[] = [];
    for (const m of milestones) {
      if (!m.due_date) { undated.push(m); continue; }
      const due = new Date(m.due_date + 'T00:00:00');
      let inRange = true;
      if (p.start_date && due < new Date(p.start_date + 'T00:00:00')) inRange = false;
      if (p.end_date && due > new Date(p.end_date + 'T23:59:59')) inRange = false;
      if (inRange) dated.push(m);
    }
    dated.sort((a, b) => {
      if (a.computed_status === 'reached' && b.computed_status !== 'reached') return 1;
      if (b.computed_status === 'reached' && a.computed_status !== 'reached') return -1;
      return (a.due_date ?? '').localeCompare(b.due_date ?? '');
    });
    return { dated, undated };
  });

  // 当前有效任务集：选了周期就只留 period 内的，否则全项目
  const effectiveTasks = $derived.by(() => {
    if (selectedPeriod === PERIOD_ALL || !selectedPeriod) return allTasks;
    // TaskView.periods 是 { id, name, deferred_at }[] —— 用它过滤
    return allTasks.filter((task) => task.periods?.some((p) => p.id === selectedPeriod));
  });

  const isPeriodScope = $derived(selectedPeriod !== PERIOD_ALL);

  const metrics = $derived.by(() => {
    // 选中周期且 periodSummary 已回来 → 用后端算好的
    if (isPeriodScope && periodSummary) {
      const done = periodSummary.done_count;
      const byCat = periodSummary.task_by_status_category;
      const active = (byCat['active'] ?? 0) + (byCat['review'] ?? 0);
      const scheduled = effectiveTasks.filter((t) => t.start_at || t.due_at).length;
      return { total: periodSummary.task_total, done, active, overdue: periodSummary.overdue_count, scheduled };
    }
    // 全局概览优先用后端 summary
    if (!isPeriodScope && summary) {
      const done = summary.done_count;
      const byCat = summary.task_by_status_category;
      const active = (byCat['active'] ?? 0) + (byCat['review'] ?? 0);
      const scheduled = effectiveTasks.filter((task) => task.start_at || task.due_at).length;
      return { total: summary.task_total, done, active, overdue: summary.overdue_count, scheduled };
    }
    // 后端 summary 拿不到，前端算
    const tasks = effectiveTasks;
    const now = Date.now();
    const done = tasks.filter((task) => categoryOf(task) === 'done').length;
    const active = tasks.filter((task) => ['active', 'review'].includes(categoryOf(task))).length;
    const overdue = tasks.filter((task) => {
      const dueAt = toMillis(task.due_at);
      return dueAt !== null && dueAt < now && categoryOf(task) !== 'done' && categoryOf(task) !== 'canceled';
    }).length;
    const scheduled = tasks.filter((task) => task.start_at || task.due_at).length;
    return { total: tasks.length, done, active, overdue, scheduled };
  });

  // 阶段链全景:按「链:」标签把任务重组为链,跨周期统计(链天然跨周期,不跟周期筛选)。
  // 每条链一张卡:进度 + 迷你树(ChainGraph 复用详情页的拓扑分层)。
  const chains = $derived.by(() => {
    const map = new Map<string, { label: LabelView; tasks: TaskView[] }>();
    for (const t of allTasks) {
      const cl = t.labels.find((l) => l.name.startsWith('链:'));
      if (!cl) continue;
      if (!map.has(cl.id)) map.set(cl.id, { label: cl, tasks: [] });
      map.get(cl.id)!.tasks.push(t);
    }
    return [...map.values()]
      .map((c) => ({
        ...c,
        name: c.label.name.replace(/^链:/, ''),
        done: c.tasks.filter((t) => categoryOf(t) === 'done').length,
        total: c.tasks.length
      }))
      .sort((a, b) => a.name.localeCompare(b.name));
  });

  // 阻塞热点榜:未完成任务里谁卡着最多的下游,负责人一眼定位瓶颈。
  const hotspots = $derived(
    [...allTasks]
      .filter((t) => t.blocks_open_count > 0 && categoryOf(t) !== 'done' && categoryOf(t) !== 'canceled')
      .sort((a, b) => b.blocks_open_count - a.blocks_open_count)
      .slice(0, 5)
  );
  const chainNameOf = (task: TaskView) =>
    task.labels.find((l) => l.name.startsWith('链:'))?.name.replace(/^链:/, '');

  // 预估 vs 实际工时:agent 自动预估/落账的副产品,人只审不填。
  const hoursSummary = $derived.by(() => {
    // 选中周期用 periodSummary 的工时（后端按日期窗口过滤 work_logs）
    const src = isPeriodScope ? periodSummary : summary;
    if (!src) return null;
    const actual = Number(src.actual_hours_sum);
    const estimated = src.estimated_hours_sum ? Number(src.estimated_hours_sum) : null;
    if (!actual && !estimated) return null;
    return { actual, estimated };
  });

  const schedule = $derived.by(() => {
    const entries = effectiveTasks.filter((task) => task.start_at || task.due_at).map((task) => {
      const startAt = toMillis(task.start_at) ?? toMillis(task.created_at)!;
      const dueAt = toMillis(task.due_at) ?? startAt;
      return { task, startAt, endAt: Math.max(startAt, dueAt), hasStart: Boolean(task.start_at), hasEnd: Boolean(task.due_at) };
    }).sort((left, right) => left.startAt - right.startAt || left.endAt - right.endAt);
    if (!entries.length) return { rows: [] as ScheduleRow[], ticks: [] as { position: number; label: string }[], more: 0, todayPosition: null as number | null };
    const day = 24 * 60 * 60 * 1000;
    const rawStart = Math.min(...entries.map((entry) => entry.startAt));
    const rawEnd = Math.max(...entries.map((entry) => entry.endAt), Date.now());
    const padding = Math.max(day, Math.round((rawEnd - rawStart) * 0.06));
    const rangeStart = rawStart - padding;
    const rangeEnd = Math.max(rawEnd + padding, rangeStart + day * 2);
    const range = rangeEnd - rangeStart;
    const position = (millis: number) => Math.min(100, Math.max(0, ((millis - rangeStart) / range) * 100));
    const rows = entries.slice(0, 12).map((entry) => {
      const left = position(entry.startAt);
      return { task: entry.task, left, width: Math.max(2.5, position(entry.endAt) - left), hasStart: entry.hasStart, hasEnd: entry.hasEnd, category: categoryOf(entry.task) };
    });
    const ticks = Array.from({ length: 5 }, (_, index) => {
      const ratio = index / 4;
      return { position: ratio * 100, label: formatDate(rangeStart + range * ratio) };
    });
    return { rows, ticks, more: Math.max(0, entries.length - rows.length), todayPosition: position(Date.now()) };
  });
  bindReload(() => void load());
</script>

{#if loading}
  <LoadingState label="正在加载项目概览…" />
{:else if project}
  <header class="page-head">
    <h1>{project.name}</h1>
    <a class="btn btn-primary btn-sm" href={`/projects/${project.project_key}/tasks`}>查看任务 →</a>
  </header>
  <section class="workspace-card health-card">
    <div class="card-title">
      <h2>项目健康度</h2>
      <div class="title-badges">
        {#if periods.length > 0}
          <Dropdown
            value={selectedPeriod}
            options={periodOptions}
            onselect={onPeriodSelect}
            ariaLabel="选择周期视角"
            class="scope-dropdown"
          >
            {#snippet trigger({ option })}
              <span class="dd-name">{option?.label ?? '全部任务（全局概览）'}</span>
              {#if option?.category}
                <span class="p-chip p-{option.category}">{PERIOD_STATUS_LABEL[option.category] ?? option.category}</span>
              {/if}
            {/snippet}
            {#snippet option({ option: item })}
              <span class="dd-name">{item.label}</span>
              {#if item.category}
                {@const p = periods.find((pp) => pp.id === item.value)}
                <span class="p-chip p-{item.category}">{PERIOD_STATUS_LABEL[item.category] ?? item.category}</span>
                {#if p}<span class="dd-count">{p.task_done}/{p.task_total}</span>{/if}
              {/if}
            {/snippet}
          </Dropdown>
        {/if}
      </div>
    </div>
    <div class="metric-row">
      <div><strong class="m-total">{metrics.total}</strong><span>{isPeriodScope ? '周期内任务' : '全部任务'}</span></div><div><strong class="m-active">{metrics.active}</strong><span>进行中 / 评审中</span></div><div><strong class="m-done">{metrics.done}</strong><span>已完成</span></div><div class:metric-alert={metrics.overdue > 0}><strong class="m-overdue">{metrics.overdue}</strong><span>逾期未完成</span></div>
    </div>
    <div class="schedule-summary"><span>已排期 <strong>{metrics.scheduled}</strong> / {metrics.total} 项</span>{#if metrics.total}<span class="schedule-progress"><i style={`width: ${(metrics.scheduled / metrics.total) * 100}%`}></i></span>{/if}</div>
    {#if project?.current_period && !isPeriodScope}
      {@const period = project.current_period}
      <div class="schedule-summary period-summary"><span>当前周期 <strong>{period.name}</strong> · 已完成 {period.task_done}/{period.task_total}{period.end_date ? ` · 至 ${period.end_date}` : ''}</span>{#if period.task_total}<span class="schedule-progress"><i class="period-progress" style={`width: ${Math.min(100, (period.task_done / period.task_total) * 100)}%`}></i></span>{/if}</div>
    {/if}
    {#if isPeriodScope && periodSummary}
      <div class="schedule-summary period-summary"><span>本周期 <strong>{periodSummary.period_name}</strong> · 完成率 {periodSummary.completion_rate}%{periodSummary.end_date ? ` · 至 ${periodSummary.end_date}` : ''}</span><span class="schedule-progress"><i class="period-progress" style={`width: ${metrics.total ? (metrics.done / metrics.total) * 100 : 0}%`}></i></span></div>
    {/if}
    {#if hoursSummary}
      {@const hours = hoursSummary}
      <div class="schedule-summary hours-summary"><span>工时 <strong>实际 {hours.actual.toFixed(1)}h</strong>{#if hours.estimated} / 预估 {hours.estimated.toFixed(1)}h{/if}</span>{#if hours.estimated}<span class="schedule-progress"><i class="hours-progress" class:hours-over={hours.actual > hours.estimated} style={`width: ${Math.min(100, (hours.actual / hours.estimated) * 100)}%`}></i></span>{/if}</div>
    {/if}
  </section>
  <section class="workspace-card schedule-card">
    <div class="card-title"><div><h2>{isPeriodScope ? '周期节奏' : '项目节奏'}</h2></div><a href={`/projects/${project.project_key}/tasks${isPeriodScope && selectedPeriod ? `?period_id=${selectedPeriod}` : ''}`}>补充任务排期</a></div>
    {#if schedule.rows.length}
      <div class="schedule-legend"><span class="legend todo">待处理</span><span class="legend active">进行中</span><span class="legend review">评审中</span><span class="legend done">已完成</span></div>
      <div class="schedule-scroll"><div class="schedule-chart">
        <div class="schedule-axis"><span></span><div class="axis-track">{#each schedule.ticks as tick}<span class="axis-tick" style={`left: ${tick.position}%`}>{tick.label}</span>{/each}</div></div>
        {#each schedule.rows as row (row.task.id)}
          <a class="schedule-row" href={`/tasks/${row.task.task_key}`} title={`${row.task.task_key} · ${row.task.title}`}><div class="schedule-task"><span>{row.task.task_key}</span><strong>{row.task.title}</strong></div><div class="timeline-track">{#if schedule.todayPosition !== null}<i class="today-line" style={`left: ${schedule.todayPosition}%`} aria-label="今天"></i>{/if}<span class={`schedule-bar ${row.category}`} class:missing-start={!row.hasStart} class:missing-end={!row.hasEnd} style={`left: ${row.left}%; width: ${row.width}%`}></span></div></a>
        {/each}
      </div></div>
      {#if schedule.more}<p class="more-schedule">为保证图表可读性，当前展示最早排期的 12 项任务；另有 {schedule.more} 项已排期任务。</p>{/if}
    {:else}<EmptyState title="还没有可展示的任务排期" icon="clipboard" actionHref={`/projects/${project.project_key}/tasks`} actionLabel="前往任务列表" />{/if}
  </section>

  <!-- 里程碑概览：全局时显示全部，选周期时按日期范围过滤 -->
  {#if milestones.length > 0}
    <section class="workspace-card milestones-card">
      <div class="card-title">
        <div>
          <h2>{isPeriodScope ? '本周期里程碑' : '里程碑概览'}</h2>
          {#if isPeriodScope}
            <p class="subtle">按里程碑截止日期落在周期窗口内自动关联</p>
          {/if}
        </div>
        <a href={`/projects/${projectKey}/milestones`}>管理里程碑 →</a>
      </div>
      {#if effectiveMilestones.dated.length || effectiveMilestones.undated.length}
        <div class="milestone-grid">
          {#each effectiveMilestones.dated as m (m.id)}
            <a class="milestone-card" class:reached={m.computed_status === 'reached'} href={`/projects/${projectKey}/milestones`} title="点击管理">
              <div class="card-head">
                <div class={`status-pill ${MS_CLASS[m.computed_status] ?? 'ms-none'}`}>{MS_LABEL[m.computed_status] ?? m.computed_status}</div>
              </div>
              <strong class="name">{m.name}</strong>
              <div class="meta">
                {#if m.due_date}
                  <span>截止 {m.due_date}</span>
                {:else}
                  <span class="muted">无截止</span>
                {/if}
                <span>· {m.task_total > 0 ? `任务 ${m.task_done}/${m.task_total}` : '未关联任务'}</span>
              </div>
              <div class="progress">
                <div class="bar"><div class="fill" style={`width: ${m.progress_percent}%`}></div></div>
                <span class="pct">{m.progress_percent}%</span>
              </div>
            </a>
          {/each}
          {#if effectiveMilestones.undated.length}
            <div class="undated-group">
              <p class="undated-title">无截止日期（{effectiveMilestones.undated.length}）</p>
              {#each effectiveMilestones.undated as m (m.id)}
                <a class="undated-item" href={`/projects/${projectKey}/milestones`}>
                  <span>{m.name}</span>
                  <span class="muted">{m.task_total > 0 ? `${m.task_done}/${m.task_total} 任务` : '未关联任务'}</span>
                </a>
              {/each}
            </div>
          {/if}
        </div>
      {:else}
        <EmptyState title="本周期内没有里程碑" size="sm" />
      {/if}
    </section>
  {/if}

  {#if chains.length > 0}
    <section class="workspace-card chains-card">
      <div class="card-title">
        <div>
          <h2>阶段链</h2>
          <p class="subtle">全链拓扑与进度 · 跨周期统计</p>
        </div>
        <a href={`/projects/${projectKey}/tasks?view=board`}>任务看板 →</a>
      </div>
      {#if hotspots.length > 0}
        <div class="hotspots">
          <span class="hotspots-label">阻塞热点</span>
          <div class="hotspot-list">
            {#each hotspots as t (t.id)}
              {@const cname = chainNameOf(t)}
              <a class="hotspot" href={`/tasks/${t.task_key}`} title={`${t.task_key} · ${t.title}`}>
                <span class="task-key">{t.task_key}</span>
                <strong>{t.title}</strong>
                {#if cname}<span class="hotspot-chain"><Icon name="link" size={12} /> {cname}</span>{/if}
                <span class="hotspot-count">阻塞 {t.blocks_open_count} 项</span>
              </a>
            {/each}
          </div>
        </div>
      {/if}
      <div class="chain-grid">
        {#each chains as chain (chain.label.id)}
          <div class="chain-card">
            <div class="chain-head">
              <strong class="chain-name" title={`链:${chain.name}`}><Icon name="link" size={13} /> {chain.name}</strong>
              <span class="chain-progress-label">{chain.done}/{chain.total}</span>
            </div>
            <div class="bar"><div class="fill" style={`width: ${chain.total ? (chain.done / chain.total) * 100 : 0}%`}></div></div>
            <div class="chain-tree">
              <ChainGraph members={chain.tasks} edges={projectEdges} {statuses} compact />
            </div>
          </div>
        {/each}
      </div>
    </section>
  {/if}

{/if}

<style>
  h2, p { margin: 0; } h2 { font-size: 16px; font-weight: 500; }
  /* .page-head 全局已 space-between, 这里加 title 字号 + 更大间距 */
  .page-head { margin-bottom: 16px; }
  .page-head h1 { margin: 0; font-size: 20px; font-weight: 600; }
  .health-card { display: grid; align-content: start; margin-bottom: 18px; }
  .card-title { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; margin-bottom: 20px; } .card-title a { flex: none; color: var(--color-primary); font-size: 13px; font-weight: 500; }
  .metric-row { display: grid; grid-template-columns: repeat(4, 1fr); gap: 10px; } .metric-row > div { display: grid; gap: 5px; padding: 14px; background: var(--color-surface-sunken); border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); } .metric-row > div.metric-alert { border-color: color-mix(in srgb, var(--color-danger) 45%, var(--color-border)); } .metric-row strong { font-size: 24px; font-weight: 500; } .metric-row span { color: var(--color-text-muted); font-size: 12px; }
  /* 健康度指标按状态着色 */
  .metric-row .m-total { color: var(--color-text); }
  .metric-row .m-active { color: var(--color-primary-strong); }
  .metric-row .m-done { color: var(--color-success); }
  .metric-row .m-overdue { color: var(--color-danger); }
  .schedule-summary { display: grid; grid-template-columns: auto minmax(100px, 1fr); align-items: center; gap: 10px; margin-top: 16px; color: var(--color-text-muted); font-size: 12px; } .schedule-summary strong { color: var(--color-text-primary); } .schedule-progress { display: block; height: 6px; overflow: hidden; border-radius: 999px; background: var(--color-surface-sunken); } .schedule-progress i { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); }
  .title-badges { display: flex; align-items: center; gap: 8px; } .period-summary { margin-top: 10px; } .period-progress { background: var(--status-active); }
  .hours-summary { margin-top: 10px; } .hours-progress { background: var(--color-success); } .hours-progress.hours-over { background: var(--color-danger); }
  .schedule-card { margin-bottom: 18px; } .schedule-legend { display: flex; flex-wrap: wrap; gap: 8px 14px; margin: -4px 0 16px; color: var(--color-text-muted); font-size: 12px; } .legend { display: inline-flex; align-items: center; gap: 6px; } .legend::before { width: 8px; height: 8px; border-radius: 50%; background: var(--color-text-muted); content: ''; } .legend.active::before { background: var(--color-primary); } .legend.review::before { background: var(--color-warning); } .legend.done::before { background: var(--color-success); }
  .schedule-scroll { overflow-x: auto; padding-bottom: 4px; } .schedule-chart { min-width: 670px; } .schedule-axis, .schedule-row { display: grid; grid-template-columns: minmax(190px, 0.8fr) minmax(430px, 2.2fr); gap: 16px; } .schedule-axis { margin-bottom: 6px; } .axis-track { position: relative; height: 22px; border-bottom: 1px solid var(--color-border); } .axis-tick { position: absolute; bottom: 4px; color: var(--color-text-muted); font-size: 11px; transform: translateX(-50%); white-space: nowrap; } .axis-tick:first-child { transform: none; } .axis-tick:last-child { transform: translateX(-100%); }
  .schedule-row { align-items: center; min-height: 42px; color: var(--color-text-primary); } .schedule-row:hover .schedule-task strong { color: var(--color-primary); } .schedule-task { display: flex; min-width: 0; align-items: center; gap: 8px; } .schedule-task span { flex: none; color: var(--color-primary-strong); font-family: var(--font-mono); font-size: 11px; } .schedule-task strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; font-weight: 500; }
  .timeline-track { position: relative; height: 30px; border-radius: var(--radius-sm); background: repeating-linear-gradient(to right, transparent 0, transparent calc(25% - 1px), var(--color-border-weak) calc(25% - 1px), var(--color-border-weak) 25%); } .today-line { position: absolute; z-index: 2; top: -5px; bottom: -5px; width: 1px; background: color-mix(in srgb, var(--color-danger) 68%, transparent); pointer-events: none; } .schedule-bar { position: absolute; z-index: 1; top: 9px; height: 12px; min-width: 12px; border-radius: 999px; background: var(--color-text-muted); box-shadow: 0 0 0 1px color-mix(in srgb, var(--color-text-primary) 12%, transparent); } .schedule-bar.active { background: var(--color-primary); } .schedule-bar.review { background: var(--color-warning); } .schedule-bar.done { background: var(--color-success); } .schedule-bar.missing-start { border-left: 2px dashed color-mix(in srgb, var(--color-text-primary) 70%, transparent); border-radius: 2px 999px 999px 2px; } .schedule-bar.missing-end { border-right: 2px dashed color-mix(in srgb, var(--color-text-primary) 70%, transparent); border-radius: 999px 2px 2px 999px; } .schedule-bar.missing-start.missing-end { border-radius: 2px; }
  .more-schedule { margin-top: 12px; color: var(--color-text-muted); font-size: 12px; }
  @media (max-width: 680px) { .metric-row { grid-template-columns: repeat(2, 1fr); } .card-title { display: grid; } .schedule-summary { grid-template-columns: 1fr; } }

  /* 周期视角切换下拉：触发框/选项均为「名称 + 状态 chip」 */
  .scope-dropdown { min-width: 260px; max-width: 340px; }
  .p-chip { flex: none; padding: 2px 8px; border-radius: 999px; font-size: 11.5px; white-space: nowrap; }
  .p-chip.p-active { color: var(--color-success); background: color-mix(in srgb, var(--color-success) 14%, transparent); }
  .p-chip.p-planned { color: var(--color-primary-strong); background: color-mix(in srgb, var(--color-primary) 12%, transparent); }
  .p-chip.p-closed { color: var(--color-text-muted); background: var(--color-surface-sunken); }
  .dd-name { overflow: hidden; text-overflow: ellipsis; }
  .dd-count { flex: none; margin-left: auto; color: var(--color-text-muted); font-size: 12px; }

  /* 里程碑概览卡片 */
  .milestones-card { margin-bottom: 18px; }
  .subtle { margin-top: 2px; font-size: 12px; color: var(--color-text-muted); font-weight: 400; }
  .milestone-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 10px;
  }
  .milestone-card {
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    padding: 12px 14px;
    background: var(--color-surface);
    text-decoration: none;
    color: inherit;
    display: grid;
    gap: 6px;
    transition: border-color 0.15s;
  }
  .milestone-card:hover { border-color: var(--color-primary); }
  .milestone-card.reached { opacity: 0.75; }
  .milestone-card.reached .name { text-decoration: line-through; color: var(--color-text-muted); }
  .milestone-card .card-head { display: flex; justify-content: flex-start; }
  .milestone-card .name { font-size: 14px; font-weight: 600; color: var(--color-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .milestone-card .meta { display: flex; gap: 6px; font-size: 12px; color: var(--color-text-muted); }
  .milestone-card .meta .muted { color: var(--color-text-muted); font-style: italic; }
  .milestone-card .progress { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .milestone-card .bar { flex: 1; height: 5px; background: var(--color-bg-muted); border-radius: 3px; overflow: hidden; }
  .milestone-card .fill { height: 100%; border-radius: 3px; background: var(--color-primary); }
  .milestone-card .pct { font-size: 11px; color: var(--color-text-muted); min-width: 28px; text-align: right; }

  /* 里程碑状态 pill */
  .status-pill.ms-none { background: var(--color-bg-muted); color: var(--color-text-muted); padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }
  .status-pill.ms-ok { background: color-mix(in srgb, var(--color-primary) 14%, transparent); color: var(--color-primary); padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }
  .status-pill.ms-done { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }
  .status-pill.ms-risk { background: color-mix(in srgb, var(--color-warning) 14%, transparent); color: var(--color-warning); padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }
  .status-pill.ms-delayed { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }

  .undated-group { grid-column: 1 / -1; border-top: 1px dashed var(--color-border); padding-top: 10px; }
  .undated-title { font-size: 12px; color: var(--color-text-muted); margin-bottom: 6px; }
  .undated-item { display: flex; justify-content: space-between; padding: 4px 0; font-size: 13px; color: var(--color-text-secondary); text-decoration: none; }
  .undated-item:hover { color: var(--color-primary); }
  .undated-item .muted { color: var(--color-text-muted); font-size: 12px; }

  /* 阶段链区块:阻塞热点榜 + 链卡片(进度条 + 迷你树) */
  .chains-card { margin-bottom: 18px; }
  .hotspots { margin: -6px 0 14px; }
  .hotspots-label { display: block; margin-bottom: 8px; font-size: 12px; color: var(--color-text-muted); }
  .hotspot-list { display: flex; flex-direction: column; }
  .hotspot {
    display: flex; align-items: center; gap: 10px;
    padding: 9px 12px;
    border: 1px solid transparent; border-radius: var(--radius-sm);
    text-decoration: none;
    color: var(--color-text-secondary);
  }
  .hotspot + .hotspot { border-top: 1px solid var(--color-border); }
  .hotspot:hover { background: var(--color-surface-sunken); }
  .hotspot .task-key { flex: none; color: var(--color-danger); font-family: var(--font-mono); font-size: 11px; font-weight: 600; }
  .hotspot strong { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 500; }
  .hotspot-chain { flex: none; margin-left: auto; color: var(--color-text-muted); font-size: 12px; }
  .hotspot-count { flex: none; color: var(--color-danger); font-size: 12px; font-weight: 600; }
  .chain-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(280px, 1fr)); gap: 10px; }
  .chain-card {
    border: 1px solid var(--color-border); border-radius: var(--radius-md);
    padding: 10px 12px; background: var(--color-surface);
    display: grid; gap: 7px; align-content: start;
  }
  .chain-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .chain-name { font-size: 13px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chain-progress-label { flex: none; font-size: 12px; color: var(--color-text-muted); }
  .chain-card .bar { height: 5px; background: var(--color-bg-muted); border-radius: 3px; overflow: hidden; }
  .chain-card .fill { height: 100%; border-radius: 3px; background: var(--color-primary); }
  .chain-tree { overflow-x: auto; padding: 2px 0; }
</style>
