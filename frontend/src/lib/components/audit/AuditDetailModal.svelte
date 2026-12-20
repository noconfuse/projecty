<script lang="ts">
  import Modal from '$lib/components/Modal.svelte';
  import RiskBadge, { maxRiskLevel } from '$lib/components/audit/RiskBadge.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { humanizeAction, humanizeSummary } from '$lib/components/audit/action-labels';
  import type { OperationLog } from '$lib/api/types';

  let {
    open = false,
    log = null,
    onClose,
  }: {
    open?: boolean;
    log: OperationLog | null;
    onClose?: () => void;
  } = $props();

  // 风险标记直接消费后端 risk_flags（docs/14 §5.5），前端不再自行计算
  const riskLevel = $derived(maxRiskLevel(log?.risk_flags));
  const riskReasons = $derived(log?.risk_flags?.map((f) => f.reason) ?? []);

  // —— 时间格式化（浏览器本地时区） ——
  const formatDateTime = (value: string) => {
    const d = new Date(value);
    const fmt = new Intl.DateTimeFormat('zh-CN', {
      year: 'numeric', month: '2-digit', day: '2-digit',
      hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false,
    });
    return fmt.format(d);
  };

  // —— Priority 映射（从 snapshot 里取）。色点与 PriorityPill 同语言,不再用 emoji ——
  type PriorityInfo = { label: string; color: string; };
  const priorityMap: Record<string, PriorityInfo> = {
    urgent:  { label: '紧急', color: '#eb5757' },
    high:    { label: '高',   color: '#cf5a33' },
    medium:  { label: '中',   color: '#ddd34f' },
    low:     { label: '低',   color: '#3d9a6c' },
    none:    { label: '无',   color: '#9696a0' },
  };
  function extractPriority(snapshot: unknown): PriorityInfo | null {
    if (!snapshot || typeof snapshot !== 'object') return null;
    const obj = snapshot as Record<string, unknown>;
    const key = (obj.priority_name ?? obj.priority) as string | undefined;
    if (!key) return null;
    // 先按英文 key 匹配，再尝试中文
    const hit = priorityMap[key.toLowerCase()];
    if (hit) return hit;
    // 中文回退
    for (const [, info] of Object.entries(priorityMap)) {
      if (key.includes(info.label)) return info;
    }
    return null;
  }

  // —— 从 snapshot 里取 task_type ——
  function extractTaskType(snapshot: unknown): string | null {
    if (!snapshot || typeof snapshot !== 'object') return null;
    const obj = snapshot as Record<string, unknown>;
    const t = obj.task_type as string | undefined;
    return t ?? null;
  }
  const taskTypeMap: Record<string, string> = {
    feature: '新功能', bug: '缺陷', design: '设计', revert: '回滚',
    improvement: '改进', refactor: '重构', docs: '文档', chore: '杂项',
  };

  // —— 从任意 JSON 对象里取字段 ——
  function pick<T = unknown>(obj: unknown, key: string): T | undefined {
    if (!obj || typeof obj !== 'object') return undefined;
    return (obj as Record<string, unknown>)[key] as T | undefined;
  }
  function extractEstimate(snapshot: unknown): string | null {
    const v = pick(snapshot, 'estimated_hours');
    return v != null && v !== '' ? String(v) + 'h' : null;
  }
  // —— output_snapshot 对比摘要 ——
  const hasOutputSnapshot = $derived(!!log?.output_snapshot);
  const outputSnapshot = $derived(log?.output_snapshot as Record<string, unknown> | null | undefined);
  const beforeAfterComparisons = $derived.by(() => {
    if (!log || !hasSnapshot || !hasOutputSnapshot || !outputSnapshot) return [];
    const before = log.snapshot as Record<string, unknown>;
    const after = outputSnapshot;
    const fields: { key: string; label: string }[] = [
      { key: 'status', label: '状态' },
      { key: 'status_id', label: '状态ID' },
      { key: 'priority', label: '优先级' },
      { key: 'priority_name', label: '优先级' },
      { key: 'assignee_id', label: '负责人' },
      { key: 'reviewer_id', label: '评审人' },
      { key: 'estimated_hours', label: '预估工时' },
      { key: 'title', label: '标题' },
    ];
    const out: { label: string; before: unknown; after: unknown }[] = [];
    for (const f of fields) {
      const b = before[f.key];
      const a = after[f.key];
      if (b !== undefined && a !== undefined && b !== a) {
        out.push({ label: f.label, before: b, after: a });
      }
    }
    return out;
  });

  // —— 是否有 status 变更 ——
  const hasStatusTransition = $derived(!!(log?.from_status_name && log?.to_status_name && log.from_status_name !== log.to_status_name));

  // —— 前端 fallback 拼 human_summary ——
  const builtSummary = $derived.by(() => {
    if (!log) return '';
    const taskLabel = log.task_key && log.task_title
      ? `${log.task_key}「${log.task_title}」`
      : log.task_key ?? log.task_title ?? (log.target_type ? `${log.target_type}` : '');
    const actionLabel = log.action === 'status_transition'
      ? (hasStatusTransition ? `从「${log.from_status_name}」→「${log.to_status_name}」` : '改状态')
      : humanizeAction(log).text;
    if (log.action === 'status_transition' && hasStatusTransition) {
      return `将 ${taskLabel} ${actionLabel}`;
    }
    return `${actionLabel} ${taskLabel}`;
  });

  const displaySummary = $derived(log?.human_summary?.trim() ? humanizeSummary(log) : builtSummary);

  // —— 操作人显示名 ——
  const actorLabel = $derived(log?.actor_name ?? log?.actor_user_id ?? '—');

  // —— Agent 显示 ——
  const agentName = $derived(log?.agent_info?.name ?? null);
  const agentModel = $derived(log?.agent_info?.model ?? null);

  // —— 判断 snapshot / diff / input_snapshot 可用 ——
  function isRecord(v: unknown): v is Record<string, unknown> {
    return !!v && typeof v === 'object' && !Array.isArray(v);
  }
  const hasInputSnapshot = $derived(!!log?.input_snapshot);
  const hasDiff = $derived(isRecord(log?.diff));
  const hasSnapshot = $derived(isRecord(log?.snapshot));
  const hasJsonDump = $derived(hasInputSnapshot || hasDiff || hasSnapshot || hasOutputSnapshot);

  // —— 从 snapshot 派生的展示值 ——
  const ctxPriority = $derived(log ? extractPriority(log.snapshot) : null);
  const ctxTaskType = $derived(log ? extractTaskType(log.snapshot) : null);
  const ctxEstimate = $derived(log ? extractEstimate(log.snapshot) : null);
</script>

<Modal open={open} title="审计详情" width={680} onClose={onClose}>
  {#if log}
    <div class="detail-wrap">
      <!-- ═══ 顶部：Agent 徽章 + 时间 + 人工纠偏 icon ═══ -->
      <header class="top-bar">
        <div class="top-left">
          {#if agentName}
              <span class="agent-badge">
              <span class="agent-icon"><Icon name="bot" size={12} /></span>
              <span class="agent-name">{agentName}</span>
              {#if agentModel}<span class="agent-model">· {agentModel}</span>{/if}
            </span>
          {:else}
            <span class="agent-badge human">
              <span class="agent-icon"><Icon name="users" size={12} /></span>
              <span class="agent-name">{actorLabel}</span>
            </span>
          {/if}
          <span
            class="request-source"
            class:mcp={log.request_source === 'mcp'}
            class:openapi={log.request_source === 'openapi'}
            class:system={log.request_source === 'system'}
            class:web={log.request_source === 'web' || !log.request_source}
          >{log.request_source || 'web'}</span>
        </div>
        <div class="top-right">
          <span class="mono time-text">{formatDateTime(log.created_at)}</span>
        </div>
      </header>

      <!-- ═══ 操作摘要卡片（大标题） ═══ -->
      <section class="card summary-card">
        <div class="summary-title">{displaySummary}</div>
        {#if hasStatusTransition}
          <div class="status-flow">
            <span class="status-chip from">{log.from_status_name}</span>
            <span class="arrow">→</span>
            <span class="status-chip to">{log.to_status_name}</span>
          </div>
        {/if}
        {#if riskLevel !== 'none'}
          <div class="risk-line">
            <RiskBadge level={riskLevel} />
            {#each riskReasons as reason}
              <span class="risk-reason">· {reason}</span>
            {/each}
          </div>
        {/if}
        <!-- 人工纠偏的只读痕迹（操作入口在审计列表行的操作列,详情里不重复给按钮） -->
        {#if log.review_status === 'corrected'}
          <div class="reverted-line">
            <span class="reverted-ico"><Icon name="undo" size={12} /></span>
            已由 {log.reviewed_by_name ?? '—'} 纠偏（撤回）
            {#if log.reviewed_at} · {formatDateTime(log.reviewed_at)}{/if}
            {#if log.review_note} · {log.review_note}{/if}
          </div>
        {/if}
      </section>

      <!-- ═══ 上下文卡片 ═══ -->
      <section class="card context-card">
        <div class="card-title"><span class="card-ico"><Icon name="info" size={12} /></span>上下文</div>
        <div class="context-grid">
          {#if log.task_key}
            <div class="context-item">
              <span class="ctx-key">任务</span>
              <a class="ctx-val mono ctx-link" href="/tasks/{log.task_key}" target="_blank" rel="noopener noreferrer">{log.task_key}</a>
            </div>
          {/if}
          {#if log.task_title}
            <div class="context-item full">
              <span class="ctx-key">标题</span>
              <span class="ctx-val">{log.task_title}</span>
            </div>
          {/if}
          {#if log.project_name}
            <div class="context-item">
              <span class="ctx-key">项目</span>
              {#if log.project_key}
                <a class="ctx-val ctx-link" href="/projects/{log.project_key}" target="_blank" rel="noopener noreferrer">{log.project_name}</a>
              {:else}
                <span class="ctx-val">{log.project_name}</span>
              {/if}
            </div>
          {/if}
          {#if ctxPriority}
            <div class="context-item">
              <span class="ctx-key">优先级</span>
              <span class="ctx-val" style="color:{ctxPriority.color}"><i class="prio-dot"></i>{ctxPriority.label}</span>
            </div>
          {/if}
          {#if ctxTaskType}
            <div class="context-item">
              <span class="ctx-key">类型</span>
              <span class="ctx-val">{taskTypeMap[ctxTaskType] ?? ctxTaskType}</span>
            </div>
          {/if}
          {#if log.assignee_name}
            <div class="context-item">
              <span class="ctx-key">负责人</span>
              <span class="ctx-val">{log.assignee_name}</span>
            </div>
          {/if}
          {#if ctxEstimate}
            <div class="context-item">
              <span class="ctx-key">预估</span>
              <span class="ctx-val">{ctxEstimate}</span>
            </div>
          {/if}
          {#if log.actor_name}
            <div class="context-item">
              <span class="ctx-key">操作人</span>
              <span class="ctx-val">{log.actor_name}</span>
            </div>
          {/if}
        </div>
      </section>

      <!-- ═══ 变更明细（后端 diff_display 收口：字段中文名 + ID 已 resolve） ═══ -->
      {#if log.diff_display?.length}
        <section class="card diff-card">
          <div class="card-title"><span class="card-ico"><Icon name="pencil" size={12} /></span>变更明细</div>
          <div class="diff-list">
            {#each log.diff_display as d}
              <div class="diff-item">
                <span class="diff-label">{d.label}</span>
                <span class="diff-value">{d.value}</span>
              </div>
            {/each}
          </div>
        </section>
      {/if}

      <!-- ═══ output_snapshot 对比摘要 ═══ -->
      {#if hasOutputSnapshot && outputSnapshot}
        <section class="card compare-card">
          <div class="card-title"><span class="card-ico"><Icon name="eye" size={12} /></span>操作结果</div>
          {#if beforeAfterComparisons.length > 0}
            <div class="compare-grid">
              {#each beforeAfterComparisons as cmp (cmp.label)}
                <div class="compare-item">
                  <span class="cmp-label">{cmp.label}</span>
                  <span class="cmp-before">{String(cmp.before)}</span>
                  <span class="cmp-arrow">→</span>
                  <span class="cmp-after">{String(cmp.after)}</span>
                </div>
              {/each}
            </div>
          {:else}
            <div class="compare-same">操作后关键字段未发生变化（可能是非字段变更类操作）</div>
          {/if}
        </section>
      {/if}

      <!-- ═══ 高级详情（默认折叠：原始 JSON + 审计标识） ═══ -->
      <details class="adv-details">
        <summary>高级详情</summary>
        <div class="adv-body">
          <!-- 审计标识：ID + 模块/动作（纯排障用，正常阅读不看） -->
          <div class="adv-meta">
            <span>ID: <code class="mono">{log.id}</code></span>
            {#if log.request_id}
              <span>请求 ID: <code class="mono">{log.request_id}</code></span>
            {/if}
            <span class="mono">{log.module}/{log.action}</span>
          </div>
            {#if hasInputSnapshot}
              <div class="json-block">
                <div class="json-title"><span class="json-ico"><Icon name="download" size={11} /></span>input_snapshot（Agent 意图）</div>
                <pre class="json">{JSON.stringify(log.input_snapshot, null, 2)}</pre>
              </div>
            {/if}
            {#if hasDiff}
              <div class="json-block">
                <div class="json-title"><span class="json-ico"><Icon name="swap" size={11} /></span>diff（变更字段）</div>
                <pre class="json">{JSON.stringify(log.diff, null, 2)}</pre>
              </div>
            {/if}
            {#if hasSnapshot}
              <div class="json-block">
                <div class="json-title"><span class="json-ico"><Icon name="eye" size={11} /></span>snapshot（操作前快照）</div>
                <pre class="json">{JSON.stringify(log.snapshot, null, 2)}</pre>
              </div>
            {/if}
            {#if hasOutputSnapshot}
              <div class="json-block">
                <div class="json-title"><span class="json-ico"><Icon name="upload" size={11} /></span>output_snapshot（操作后快照）</div>
                <pre class="json">{JSON.stringify(log.output_snapshot, null, 2)}</pre>
              </div>
            {/if}
          </div>
        </details>
    </div>
  {/if}
</Modal>

<style>
  .detail-wrap { display: grid; gap: 12px; }

  /* —— 顶部 Agent 栏 —— */
  .top-bar {
    display: flex; align-items: center; justify-content: space-between;
    gap: 10px; flex-wrap: wrap;
  }
  .top-left { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .top-right { display: flex; align-items: center; gap: 8px; }
  .time-text { font-size: 12px; color: var(--color-text-muted); }

  /* 摘要卡里的纠偏痕迹行（只读） */
  .reverted-line {
    font-size: 12px; color: var(--color-success);
    display: flex; align-items: center; gap: 4px; flex-wrap: wrap;
    margin-top: 2px;
  }

  .agent-badge {
    display: inline-flex; align-items: center; gap: 4px;
    padding: 3px 10px;
    background: var(--color-primary-soft);
    border: 1px solid var(--color-primary-soft);
    border-radius: 999px;
    font-size: 12px;
    color: var(--color-primary-strong);
    font-weight: 500;
  }
  .agent-badge.human { background: var(--color-surface-sunken); border-color: var(--color-border-weak); color: var(--color-text-secondary); }
  .agent-icon { display: inline-flex; line-height: 1; }
  .agent-name { font-weight: 500; }
  .agent-model { font-size: 11px; color: var(--color-text-muted); font-weight: 400; }

  .request-source {
    padding: 2px 8px; border-radius: var(--radius-sm);
    font-family: var(--font-mono); font-size: 11px;
    text-transform: lowercase;
    border: 1px solid var(--color-border-weak);
  }
  .request-source.mcp     { background: var(--color-primary-soft); color: var(--color-primary-strong); border-color: transparent; }
  .request-source.openapi { background: rgba(224, 108, 79, 0.16); color: var(--color-warning); border-color: transparent; }
  .request-source.system  { background: rgba(91, 185, 139, 0.16); color: var(--color-success); border-color: transparent; }
  .request-source.web     { background: var(--color-surface-sunken); color: var(--color-text-muted); }

  /* —— 通用卡片 —— */
  .card {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    padding: 12px 14px;
    display: grid; gap: 10px;
  }
  .card-title { display: flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--color-text-secondary); letter-spacing: 0.02em; }
  .card-ico { flex: none; display: inline-flex; }

  /* —— 摘要卡片 —— */
  .summary-card { padding: 16px 18px; background: linear-gradient(180deg, var(--color-primary-soft) 0%, var(--color-surface) 100%); }
  .summary-title {
    font-size: 16px; font-weight: 600; color: var(--color-text);
    line-height: 1.5;
  }
  .status-flow { display: flex; align-items: center; gap: 8px; margin-top: 2px; }
  .status-chip {
    display: inline-block;
    padding: 2px 10px;
    border-radius: 999px;
    font-size: 12px;
    border: 1px solid var(--color-border-weak);
  }
  .status-chip.from { background: rgba(224, 108, 79, 0.14); color: #cf5a33; border-color: rgba(224, 108, 79, 0.3); }
  .status-chip.to   { background: rgba(91, 185, 139, 0.16); color: #3d9a6c; border-color: rgba(91, 185, 139, 0.3); }
  .arrow { color: var(--color-text-muted); font-weight: 500; }
  .risk-line { display: flex; align-items: center; gap: 8px; margin-top: 2px; }
  .risk-reason { font-size: 11px; color: var(--color-text-muted); }

  /* —— 上下文卡片 —— */
  .context-grid {
    display: grid;
    grid-template-columns: 80px minmax(0, 1fr) 80px minmax(0, 1fr);
    gap: 6px 12px;
  }
  .context-item {
    display: contents;
  }
  .context-item.full {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: 80px minmax(0, 1fr);
    gap: 6px 12px;
  }
  .ctx-key { font-size: 12px; color: var(--color-text-muted); }
  .ctx-val { font-size: 12px; color: var(--color-text); word-break: break-all; }
  /* 优先级色点:currentColor 跟随外层 color(ctx-val 内联了 priority 色) */
  .prio-dot {
    display: inline-block; width: 7px; height: 7px;
    margin-right: 5px; border-radius: 50%; background: currentColor;
    vertical-align: 1px;
  }
  /* 跳到实体页(任务/项目)：继承字号,hover 出下划线 */
  .ctx-link { color: var(--color-primary-strong); text-decoration: none; }
  .ctx-link:hover { text-decoration: underline; }

  /* —— 变更明细（diff_display）：两列等权，面板宽要利用起来 —— */
  .diff-list { display: grid; gap: 6px; }
  .diff-item {
    display: grid;
    grid-template-columns: 1fr 2fr;
    gap: 16px;
    align-items: start;
  }
  .diff-label { font-size: 12px; color: var(--color-text-muted); overflow-wrap: anywhere; }
  .diff-value { font-size: 12px; color: var(--color-text); word-break: break-all; }

  /* —— output_snapshot 对比 —— */
  .compare-grid { display: grid; gap: 4px; }
  .compare-item {
    display: grid;
    grid-template-columns: 72px 1fr auto 1fr;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    padding: 3px 0;
  }
  .cmp-label { color: var(--color-text-muted); }
  .cmp-before {
    color: var(--color-text-muted);
    background: var(--color-surface-sunken);
    padding: 2px 6px; border-radius: var(--radius-sm);
    font-family: var(--font-mono); font-size: 11px;
    word-break: break-all;
  }
  .cmp-arrow { color: var(--color-text-muted); }
  .cmp-after {
    color: var(--color-text);
    background: color-mix(in srgb, var(--color-success) 10%, var(--color-surface));
    border: 1px solid color-mix(in srgb, var(--color-success) 30%, transparent);
    padding: 2px 6px; border-radius: var(--radius-sm);
    font-family: var(--font-mono); font-size: 11px;
    word-break: break-all;
  }
  .compare-same { font-size: 11px; color: var(--color-text-muted); font-style: italic; }

  /* —— 高级详情折叠 —— */
  .adv-details {
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    background: var(--color-surface-sunken);
    overflow: hidden;
  }
  .adv-details > summary {
    list-style: none; padding: 10px 14px; cursor: pointer;
    display: flex; align-items: center; gap: 8px;
    user-select: none;
    font-size: 12px; font-weight: 500; color: var(--color-text-secondary);
    border-radius: var(--radius-md);
    transition: background var(--transition-fast), color var(--transition-fast);
  }
  .adv-details > summary:hover { background: var(--color-border-weak); color: var(--color-text); }
  .adv-details > summary::-webkit-details-marker { display: none; }
  .adv-details > summary::before {
    content: '▶'; font-size: 9px; color: var(--color-text-muted);
    transition: transform var(--transition-fast);
  }
  .adv-details[open] > summary::before { transform: rotate(90deg); }
  .adv-details[open] > summary {
    border-bottom: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md) var(--radius-md) 0 0;
    margin-bottom: 12px;
  }

  .adv-body { padding: 0 14px 14px; display: grid; gap: 10px; }
  /* 高级详情顶部的审计标识行（纯排障，正常阅读不看） */
  .adv-meta {
    display: flex; align-items: center; gap: 14px; flex-wrap: wrap;
    padding: 6px 10px;
    background: var(--color-surface-sunken);
    border-radius: var(--radius-sm);
    font-size: 11px; color: var(--color-text-muted);
  }
  .adv-meta .mono { font-family: var(--font-mono); }
  .json-block { display: grid; gap: 4px; }
  .json-title { display: flex; align-items: center; gap: 5px; font-size: 11px; color: var(--color-text-muted); letter-spacing: 0.02em; }
  .json-ico { flex: none; display: inline-flex; }
  .json {
    margin: 0; padding: 8px 10px;
    font-family: var(--font-mono); font-size: 11px; line-height: 1.55;
    color: var(--color-text-secondary);
    background: var(--color-surface);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    white-space: pre-wrap; word-break: break-all;
    max-height: 260px; overflow: auto;
  }

  .mono { font-family: var(--font-mono); }
</style>
