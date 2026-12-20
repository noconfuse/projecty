<script lang="ts">
  import { onMount } from 'svelte';
  import { page } from '$app/state';import { createWorkLog, listProjectWorkLogs } from '$lib/api/work_logs';
  import { listAllProjectTasks } from '$lib/api/tasks';
  import { ApiClientError } from '$lib/api/client';
  import type { TaskView, WorkLogView } from '$lib/api/types';
  import { toast } from '$lib/features/ui/toast.svelte';
  import DatePicker from '$lib/components/DatePicker.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';

  const projectKey = $derived(String(page.params.projectKey ?? ''));

  let logs = $state<WorkLogView[]>([]);
  let totalCount = $state(0);
  let totalHours = $state(0);
  let hasMore = $state(false);
  let pageNum = $state(1);
  let loading = $state(true);
  let projectTasks = $state<TaskView[]>([]);

  // 筛选
  let dateFrom = $state('');
  let dateTo = $state('');

  // 有没有生效的筛选:决定「重置」是否可点(空的时候点了也没反应,不如置灰)。
  const hasFilters = $derived(Boolean(dateFrom || dateTo));

  const activeChips = $derived.by(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (dateFrom) chips.push({ key: 'from', label: `开始:${dateFrom}`, clear: () => { dateFrom = ''; void load(); } });
    if (dateTo) chips.push({ key: 'to', label: `结束:${dateTo}`, clear: () => { dateTo = ''; void load(); } });
    return chips;
  });

  function resetFilters() {
    dateFrom = '';
    dateTo = '';
    void load();
  }

  // 补录表单(弹窗):主路径是任务完成时自动落账,这里只兜底漏记/补记。
  let formOpen = $state(false);
  let formTaskKey = $state('');
  let formDate = $state(new Date().toISOString().slice(0, 10));
  let formHours = $state('');
  let formDesc = $state('');
  let submitting = $state(false);

  async function load() {
    loading = true;
    try {
      const response = await listProjectWorkLogs(projectKey, { date_from: dateFrom || undefined, date_to: dateTo || undefined, page: 1, page_size: 30 });
      logs = response.data.items;
      totalCount = response.data.total;
      totalHours = Number(response.data.total_hours) || 0;
      hasMore = response.data.has_more;
      pageNum = 1;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '工时加载失败');
    } finally {
      loading = false;
    }
  }

  // 加载更早的工时(倒序列表,新页追加到末尾)。
  async function loadMore() {
    try {
      const response = await listProjectWorkLogs(projectKey, { date_from: dateFrom || undefined, date_to: dateTo || undefined, page: pageNum + 1, page_size: 30 });
      logs = [...logs, ...response.data.items];
      hasMore = response.data.has_more;
      pageNum += 1;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '加载更多失败');
    }
  }

  async function loadTasks() {
    try {
      // 任务选择器要**全部**任务:以前是 `listTasks(projectKey, 1, 100)`(第 1 页),
      // 任务超过 100 个时下拉会静默缺项 —— 用户选不到自己的任务,还不知道为什么。
      projectTasks = await listAllProjectTasks(projectKey);
    } catch {
      // 任务选择器加载失败不阻塞列表,提交时后端仍会校验 task_key。
    }
  }

  async function submit() {
    const hours = parseFloat(formHours);
    if (!formTaskKey) { toast.error('请选择任务'); return; }
    if (!formDate) { toast.error('请选择日期'); return; }
    if (!Number.isFinite(hours) || hours <= 0 || hours > 24) { toast.error('工时必须是 0-24 的正数'); return; }

    submitting = true;
    try {
      await createWorkLog({ task_key: formTaskKey, work_date: formDate, hours, description: formDesc.trim() || undefined });
      toast.success('工时已记录');
      formOpen = false;
      formHours = '';
      formDesc = '';
      await load();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '提交失败');
    } finally {
      submitting = false;
    }
  }

  onMount(() => {
    void load();
    void loadTasks();
  });
</script>

<div class="work-logs-layout">
  <!-- 页头与任务/文档页同构:左 meta 右操作;筛选浮于页面背景上,白卡只包裹列表。 -->
  <header class="page-head">
    <div class="meta-row">
      {#if !loading}
        <!-- 「共 N 条」只在下方筛选行 .filter-total 出现一次(2026-10-05 去重)。 -->
        <span class="meta-item">合计 {totalHours.toFixed(2)} 小时</span>
      {/if}
    </div>
    <div class="header-actions">
      <button class="btn btn-primary btn-sm" type="button" onclick={() => (formOpen = true)}>＋ 补录工时</button>
    </div>
  </header>

  <!-- 工时流水:正常工时由任务完成时自动登记,补录走弹窗 -->
  <div class="filter-bar">
    <!-- 日期改完即生效(去掉多余的「筛选」按钮):load() 是在已取回的列表上按日期本地过滤,
         所以这里没有服务端往返,选完即时反馈。 -->
    <DatePicker value={dateFrom || null} withTime={false} placeholder="开始日期" ariaLabel="开始日期" class="boxed" onchange={(iso) => { dateFrom = iso ?? ''; void load(); }} />
    <DatePicker value={dateTo || null} withTime={false} placeholder="结束日期" ariaLabel="结束日期" class="boxed" onchange={(iso) => { dateTo = iso ?? ''; void load(); }} />
    <button class="btn btn-secondary filter-reset" type="button" onclick={resetFilters} disabled={!hasFilters}>重置</button>
  </div>

  <div class="filter-chips">
    {#if activeChips.length}<span class="filter-count">已选 {activeChips.length} 项</span>
      {#each activeChips as chip (chip.key)}<span class="filter-tag">{chip.label}<button type="button" aria-label="取消筛选" onclick={chip.clear}>×</button></span>{/each}
    {/if}
    <span class="filter-total">共 {totalCount} 条</span>
  </div>

  {#if loading}
    <LoadingState label="正在加载…" />
  {:else if logs.length === 0}
    <EmptyState
      title={hasFilters ? '没有匹配的工时记录' : '还没有工时记录'}
      icon={hasFilters ? 'search' : 'log'}
      actionLabel={hasFilters ? '重置筛选' : undefined}
      onAction={hasFilters ? resetFilters : undefined}
    />
  {:else}
    <section class="workspace-card list-card">
      <div class="log-table">
        <div class="log-head">
          <span>日期</span>
          <span>任务</span>
          <span>工时</span>
          <span>负责人</span>
          <span>备注</span>
        </div>
        {#each logs as log (log.id)}
          <div class="log-row">
            <time>{log.work_date}</time>
            <a class="task-link" href={`/tasks/${log.task_key}`}>{log.task_key ?? '(未关联)'}</a>
            <strong>{parseFloat(log.hours).toFixed(2)} h</strong>
            <span>{log.user_name}</span>
            <span class="desc">{log.description ?? '-'}</span>
          </div>
        {/each}
      </div>
      {#if hasMore}
        <button class="feed-expand" type="button" onclick={() => void loadMore()}>加载更多</button>
      {/if}
    </section>
  {/if}
</div>

<!-- 补录弹窗:手动录入是兜底入口,正常工时由任务完成时自动登记 -->
<Modal open={formOpen} title="补录工时" width={440} onClose={() => (formOpen = false)}>
  <form id="project-work-log-form" class="form-stack" onsubmit={(e) => { e.preventDefault(); submit(); }}>
    <label>
      <span>任务 <em>*</em></span>
      <Dropdown
        value={formTaskKey}
        options={projectTasks.map((t) => ({ value: t.task_key, label: `${t.task_key} · ${t.title}` }))}
        placeholder="选择任务"
        ariaLabel="选择补录任务"
        class="boxed"
        searchable
        onselect={(value) => (formTaskKey = value)}
      />
    </label>
    <div class="wl-modal-row">
      <label>
        <span>日期 <em>*</em></span>
        <DatePicker value={formDate || null} withTime={false} ariaLabel="补录日期" class="boxed" disabled={submitting} onchange={(iso) => (formDate = iso ?? '')} />
      </label>
      <label>
        <span>工时 (小时) <em>*</em></span>
        <input class="field wl-modal-hours" type="number" step="0.25" min="0.25" max="24" placeholder="2.5" bind:value={formHours} disabled={submitting} />
      </label>
    </div>
    <label>
      <span>备注</span>
      <input class="field" type="text" maxlength="500" placeholder="做了什么(可选)" bind:value={formDesc} disabled={submitting} />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (formOpen = false)} disabled={submitting}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-work-log-form" disabled={submitting}>
      {submitting ? '提交中…' : '补录工时'}
    </button>
  {/snippet}
</Modal>

<style>
  /* .page-head / .meta-row / .meta-item / .sep / .header-actions 已统一在 components.css */
  .work-logs-layout { display: grid; }

  .form-stack label { font-size: 13px; }
  .form-stack label > span { color: var(--color-text-secondary); font-weight: 500; }
  .form-stack em { color: var(--color-danger); font-style: normal; }
  .form-stack input { width: 100%; min-width: 0; }
  .form-stack :global(.dd-trigger) { width: 100%; min-width: 0; }
  .wl-modal-row { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .wl-modal-hours { text-align: right; font-variant-numeric: tabular-nums; }

  /* .filter-bar / .filter-reset / .filter-chips 已统一在 components.css */

  .log-table { overflow: auto; }
  .log-head, .log-row { display: grid; grid-template-columns: 120px 160px 100px 120px minmax(200px, 1fr); gap: 14px; align-items: center; min-width: 700px; }
  .log-head { padding: 10px 0; color: var(--color-text-muted); font-size: 12px; font-weight: 600; border-bottom: 1px solid var(--color-border); }
  .log-row { padding: 12px 0; border-top: 1px solid var(--color-border); font-size: 13px; }
  .log-row strong { color: var(--color-primary); font-variant-numeric: tabular-nums; }
  .task-link { color: var(--color-primary-strong); font-family: var(--font-mono); font-size: 12px; text-decoration: none; }
  .task-link:hover { text-decoration: underline; }
  .desc { color: var(--color-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  @media (max-width: 720px) {
    .log-head, .log-row { grid-template-columns: 1fr 1fr; min-width: 0; }
    .log-head span:nth-child(3), .log-head span:nth-child(4), .log-row strong, .log-row span:nth-child(4) { display: none; }
  }
</style>
