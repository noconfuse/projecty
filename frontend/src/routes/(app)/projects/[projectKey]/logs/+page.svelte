<script lang="ts">
  import { onMount } from 'svelte';
  import { page } from '$app/state';
  import { listProjectLogs, listProjectLogFacets, downloadProjectLogs } from '$lib/api/audit';
  import { ApiClientError } from '$lib/api/client';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import RiskBadge, { maxRiskLevel } from '$lib/components/audit/RiskBadge.svelte';
  import AuditDetailModal from '$lib/components/audit/AuditDetailModal.svelte';
  import {
    actionFacetLabel,
    humanizeAction,
    humanizeSummary,
    moduleLabel,
    targetSummary as humanizeTarget,
    targetTypeLabel,
  } from '$lib/components/audit/action-labels';
  import type { AuditFacet, OperationLog } from '$lib/api/types';

  const projectKey = $derived(String(page.params.projectKey ?? ''));
  const PAGE_SIZE = 50;

  let logs = $state<OperationLog[]>([]);
  let loading = $state(true);
  let exporting = $state(false);
  let currentPage = $state(1);
  let total = $state(0);
  let hasMore = $state(false);

  // 筛选:关键词走后端模糊匹配,模块/动作/目标类型走精确匹配(选项来自 facets 接口,不硬编码后端模块名)
  let keyword = $state('');
  let moduleFilter = $state('');
  let actionFilter = $state('');
  let targetTypeFilter = $state('');
  let facets = $state<{ modules: AuditFacet[]; actions: AuditFacet[]; target_types: AuditFacet[] }>({ modules: [], actions: [], target_types: [] });

  const hasFilter = $derived(Boolean(keyword.trim() || moduleFilter || actionFilter || targetTypeFilter));
  // 空字符串选项代表「不过滤」,与 Dropdown 的空值占位语义一致
  // 展示文案中文化(labelOf),但 option 的 value 仍是后端原值,筛选传参不受影响
  const facetOptions = (items: AuditFacet[], allLabel: string, labelOf: (value: string) => string) => [
    { value: '', label: allLabel },
    ...items.map((item) => ({ value: item.value, label: `${labelOf(item.value)} · ${item.count}` }))
  ];
  const moduleOptions = $derived(facetOptions(facets.modules, '全部模块', moduleLabel));
  const actionOptions = $derived(facetOptions(facets.actions, '全部动作', actionFacetLabel));
  const targetTypeOptions = $derived(facetOptions(facets.target_types, '全部目标类型', targetTypeLabel));

  async function load(targetPage = 1) {
    loading = true;
    try {
      const response = await listProjectLogs(projectKey, targetPage, PAGE_SIZE, {
        keyword,
        module: moduleFilter || undefined,
        action: actionFilter || undefined,
        targetType: targetTypeFilter || undefined
      });
      logs = response.data.items;
      currentPage = response.data.page;
      total = response.data.total;
      hasMore = response.data.has_more;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '日志加载失败');
    } finally {
      loading = false;
    }
  }

  function clearFilters() {
    keyword = '';
    moduleFilter = '';
    actionFilter = '';
    targetTypeFilter = '';
    void load(1);
  }

  onMount(async () => {
    // 筛选项与首页日志并行拉取;筛选项失败不影响日志本身
    const [facetResponse] = await Promise.all([listProjectLogFacets(projectKey).catch(() => null), load(1)]);
    if (facetResponse) facets = { modules: facetResponse.data.modules, actions: facetResponse.data.actions, target_types: facetResponse.data.target_types };
  });

  async function exportLogs() {
    exporting = true;
    try {
      const blob = await downloadProjectLogs(projectKey);
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement('a');
      anchor.href = url;
      anchor.download = `${projectKey}-operation-logs.csv`;
      anchor.click();
      URL.revokeObjectURL(url);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '导出失败');
    } finally {
      exporting = false;
    }
  }

  const formatDay = (value: string) => new Date(value).toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' });
  const formatClock = (value: string) => new Date(value).toLocaleTimeString('zh-CN', { hour12: false });

  // humanizeAction / humanizeTarget / humanizeSummary 统一收口在 audit/action-labels.ts（四处渲染共用一份映射）

  // —— 详情弹层 ——
  let detailOpen = $state(false);
  let activeLog = $state<OperationLog | null>(null);
  function openDetail(log: OperationLog) { activeLog = log; detailOpen = true; }
</script>

<div class="page-head">
  <div class="meta-row">
    {#if !loading}
      <span class="meta-item">共 {total} 条</span>
      {#if hasFilter}<span class="sep">·</span><span class="meta-item">已筛选</span>{/if}
    {/if}
  </div>
  <div class="header-actions">
    <button class="btn btn-secondary btn-sm" type="button" onclick={exportLogs} disabled={exporting} title="导出当前项目的全部日志，不受上方筛选影响">
      {exporting ? '导出中…' : '导出全部日志'}
    </button>
  </div>
</div>

<div class="filter-bar">
  <form class="filter-search" onsubmit={(event) => { event.preventDefault(); void load(1); }}>
    <input class="field" bind:value={keyword} placeholder="搜索摘要、动作、目标或请求 ID" aria-label="按关键词筛选日志" />
  </form>
  <Dropdown class="boxed" value={moduleFilter} options={moduleOptions} placeholder="全部模块" ariaLabel="按模块筛选" onselect={(value) => { moduleFilter = value; void load(1); }} />
  <Dropdown class="boxed" value={actionFilter} options={actionOptions} placeholder="全部动作" ariaLabel="按动作筛选" onselect={(value) => { actionFilter = value; void load(1); }} />
  <Dropdown class="boxed" value={targetTypeFilter} options={targetTypeOptions} placeholder="全部目标类型" ariaLabel="按目标类型筛选" onselect={(value) => { targetTypeFilter = value; void load(1); }} />
  <button class="btn btn-secondary filter-reset" type="button" onclick={clearFilters} disabled={!hasFilter}>重置</button>
</div>

{#if loading && logs.length === 0}
  <LoadingState label="正在加载日志…" />
{:else if logs.length === 0}
  <EmptyState
    icon={hasFilter ? 'search' : 'log'}
    title={hasFilter ? '没有匹配的日志' : '还没有操作日志'}
    actionLabel={hasFilter ? '重置筛选' : undefined}
    onAction={hasFilter ? clearFilters : undefined}
  />
{:else}
  <section class="log-panel" class:busy={loading}>
    <div class="log-head">
      <span>时间</span>
      <span>操作</span>
      <span>来源</span>
      <span>Agent</span>
      <span>目标</span>
      <span>摘要</span>
      <span>风险</span>
    </div>
    {#each logs as log (log.id)}
      {@const riskLevel = maxRiskLevel(log.risk_flags)}
      {@const act = humanizeAction(log)}
      <button class="log-row" class:critical={riskLevel === 'critical'} class:high={riskLevel === 'high'} onclick={() => openDetail(log)}>
        <span class="log-time">
          <span class="log-day">{formatDay(log.created_at)}</span>
          <span class="log-clock">{formatClock(log.created_at)}</span>
        </span>
        <span class="log-action-cell">
          <span class="action-icon"><Icon name={act.icon} size={13} /></span>
          <span class="action-text">{act.text}</span>
          {#if act.transition && act.from && act.to && act.from !== act.to}
            <span class="status-arrow">· {act.from} → {act.to}</span>
          {/if}
        </span>
        <span>
          <span
            class="request-source-badge"
            class:mcp={log.request_source === 'mcp'}
            class:openapi={log.request_source === 'openapi'}
            class:system={log.request_source === 'system'}
            class:web={log.request_source === 'web' || !log.request_source}
          >{log.request_source || 'web'}</span>
        </span>
        <span class="agent-cell">
          {#if log.agent_info?.name}
            <span class="agent-line"><span class="agent-ico"><Icon name="bot" size={12} /></span><span class="agent-name">{log.agent_info.name}</span></span>
          {:else}
            <span class="dash">—</span>
          {/if}
        </span>
        <span class="log-target-cell" title={humanizeTarget(log)}>{humanizeTarget(log)}</span>
        <span class="log-summary" title={humanizeSummary(log)}>{humanizeSummary(log)}</span>
        <span class="risk-cell"><RiskBadge level={riskLevel} compact={true} /></span>
      </button>
    {/each}
  </section>

  <Pager page={currentPage} hasMore={hasMore} {loading} onpage={(p) => void load(p)} />
{/if}

<AuditDetailModal open={detailOpen} log={activeLog} onClose={() => { detailOpen = false; }} />

<style>
  /* .filter-bar / .filter-search / .filter-reset 已统一在 components.css */

  /* 与任务列表同一套面板语言:surface 底 + 细边框 + 圆角,表头一条实线、行一条弱线 */
  .log-panel {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    overflow-x: auto;
    transition: opacity var(--transition-fast);
  }
  /* 翻页/换筛选时压暗旧数据,避免整块表格消失再出现的跳动 */
  .log-panel.busy { opacity: 0.55; }

  .log-head,
  .log-row {
    display: grid;
    grid-template-columns: 132px 180px 90px 140px 200px minmax(0, 1fr) 70px;
    gap: 12px;
    align-items: center;
    padding: 9px 14px;
    min-width: 920px;
  }
  .log-head {
    font-size: 12px;
    color: var(--color-text-muted);
    border-bottom: 1px solid var(--color-border);
  }
  .log-row {
    font-size: 13px;
    color: var(--color-text);
    border-top: 1px solid var(--color-border-weak);
    transition: background-color var(--transition-fast);
    width: 100%;
    text-align: left;
    background: transparent;
    border-left: 3px solid transparent;
    border-right: 3px solid transparent;
  }
  .log-row:first-of-type { border-top: 0; }
  .log-row:hover { background: var(--color-hover); cursor: pointer; }
  .log-row.critical { border-left-color: var(--color-danger); background: rgba(235, 87, 87, 0.06); }
  .log-row.high     { border-left-color: var(--color-warning); background: rgba(224, 108, 79, 0.05); }

  .log-time { display: grid; gap: 1px; }
  .log-day { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-secondary); }
  .log-clock { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }

  .log-action-cell { display: flex; align-items: center; gap: 5px; min-width: 0; font-size: 12px; }
  .action-icon { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .action-text { color: var(--color-text-secondary); font-weight: 500; flex: none; }
  .status-arrow {
    font-size: 11px; color: var(--color-text-muted);
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }

  .request-source-badge {
    flex: none;
    padding: 1px 6px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    font-family: var(--font-mono);
    font-size: 11px;
    text-transform: lowercase;
    white-space: nowrap;
  }
  .request-source-badge.mcp   { background: var(--color-primary-soft);  color: var(--color-primary-strong);  border-color: transparent; }
  .request-source-badge.openapi { background: rgba(224, 108, 79, 0.16); color: var(--color-warning);         border-color: transparent; }
  .request-source-badge.system { background: rgba(91, 185, 139, 0.16);  color: var(--color-success);         border-color: transparent; }
  .request-source-badge.web    { background: var(--color-surface-sunken); color: var(--color-text-muted); border-color: var(--color-border-weak); font-size: 10px; padding: 1px 5px; }

  .agent-cell { min-width: 0; overflow: hidden; }
  .agent-line { display: inline-flex; align-items: center; gap: 4px; max-width: 100%; overflow: hidden; white-space: nowrap; font-size: 12px; color: var(--color-text-muted); }
  .agent-ico { flex: none; display: inline-flex; }
  .agent-name { overflow: hidden; text-overflow: ellipsis; }
  .dash { color: var(--color-text-muted); font-size: 12px; }

  .log-target-cell {
    font-size: 12px; color: var(--color-text-muted); min-width: 0;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }

  .log-summary { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .risk-cell { display: flex; justify-content: flex-end; }
</style>
