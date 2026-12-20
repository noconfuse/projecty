<script lang="ts">
  import { page } from '$app/state';
  import { ApiClientError } from '$lib/api/client';
  import { getProjectEfficiency } from '$lib/api/stats';
  import type { ProjectEfficiency } from '$lib/api/types';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';

  const projectKey = $derived(String(page.params.projectKey ?? ''));

  // 项目效能:周期漏斗 + 成员负载 + 交付趋势,只对项目负责人 / 超管开放。
  // 逐人的成员负载与逾期数据属管理视角;跨项目的效能总览在工作台,仅系统管理员可见。
  let efficiency = $state<ProjectEfficiency | null>(null);
  let loading = $state(true);
  let forbidden = $state(false);

  async function load() {
    loading = true;
    try {
      const res = await getProjectEfficiency(projectKey);
      efficiency = res.data;
      forbidden = false;
    } catch (error) {
      if (error instanceof ApiClientError && error.status === 403) {
        // 后端的 manager 门禁:直接输 URL / 旧书签进来的人也该看到原因,而不是空图表 + 报错 toast。
        forbidden = true;
      } else {
        toast.error(error instanceof ApiClientError ? error.message : '效能数据加载失败');
      }
    } finally {
      loading = false;
    }
  }
  bindReload(() => void load());

  // 周期漏斗:平均停留天数,横向条按最大值归一
  const CYCLE_LABELS: Record<string, string> = { todo: '待处理', active: '进行中', review: '评审中' };
  const stageCycle = $derived.by(() => {
    const list = efficiency?.stage_cycle ?? [];
    const max = Math.max(...list.map((s) => s.avg_days), 1);
    return {
      max,
      rows: list.map((s) => ({ ...s, label: CYCLE_LABELS[s.category] ?? s.category, pct: Math.max(2, (s.avg_days / max) * 100) })),
    };
  });
  const memberLoad = $derived.by(() => {
    const list = efficiency?.member_load ?? [];
    const maxOpen = Math.max(...list.map((m) => m.open), 1);
    // 条宽 = 未完成量(相对做最多的人);深色段 = 其中进行中的占比
    return list.map((m) => ({
      ...m,
      openPct: Math.max(2, (m.open / maxOpen) * 100),
      actShare: m.open > 0 ? (m.in_progress / m.open) * 100 : 0,
    }));
  });
  // 交付趋势:近 12 周新增/完成双柱,高度按最大值归一;周标签取「月-日」
  const deliveryTrend = $derived.by(() => {
    const list = efficiency?.delivery_trend ?? [];
    const max = Math.max(...list.map((t) => Math.max(t.created, t.done)), 1);
    return list.map((t) => ({
      ...t,
      label: t.week_start.slice(5),
      createdPct: Math.max(t.created > 0 ? 4 : 0, (t.created / max) * 100),
      donePct: Math.max(t.done > 0 ? 4 : 0, (t.done / max) * 100),
    }));
  });
  const trendDoneTotal = $derived(deliveryTrend.reduce((sum, t) => sum + t.done, 0));

  // ── 交付质量卡 ──
  // 评审把关与重开率是全任务通用指标（任何行业都有返工）；缺陷趋势/交付单元/阶段分布
  // 是「缺陷视角」，依赖缺陷挂父任务的挂载习惯，空态即引导。
  const quality = $derived(efficiency?.quality ?? null);
  const RESOLUTION_LABELS: Record<string, string> = { fixed: '已修复', deferred: '暂缓', wontfix: '不予修复', duplicate: '重复', unreproducible: '无法复现' };
  // 修复周期 <1 天显示小时（与周期漏斗同约定）
  function fmtDays(days: number): string {
    return days < 1 ? `${(days * 24).toFixed(1)}h` : `${days}d`;
  }
  const bugTrend = $derived.by(() => {
    const list = quality?.bug_trend ?? [];
    const max = Math.max(...list.map((t) => Math.max(t.opened, t.closed)), 1);
    return list.map((t) => ({
      ...t,
      label: t.week_start.slice(5),
      openedPct: Math.max(t.opened > 0 ? 4 : 0, (t.opened / max) * 100),
      closedPct: Math.max(t.closed > 0 ? 4 : 0, (t.closed / max) * 100),
    }));
  });
  const resolutionDist = $derived.by(() => {
    const list = quality?.resolution_dist ?? [];
    const max = Math.max(...list.map((r) => r.count), 1);
    return list.map((r) => ({ ...r, label: RESOLUTION_LABELS[r.resolution] ?? r.resolution, pct: Math.max(2, (r.count / max) * 100) }));
  });
  const byStage = $derived.by(() => {
    const list = quality?.by_stage ?? [];
    const max = Math.max(...list.map((s) => s.count), 1);
    return list.map((s) => ({ ...s, pct: Math.max(2, (s.count / max) * 100) }));
  });
  const bugDonePct = $derived(quality && quality.bug_total > 0 ? Math.round((quality.bug_done / quality.bug_total) * 100) : 0);
  const hasQuality = $derived((quality?.bug_total ?? 0) > 0 || (quality?.handover_reviewed ?? 0) > 0);
  // 缺陷趋势常驻:有数据显示图,无数据显示空态(面板完整性,用户能看到「缺陷」维度存在)
  const showBugTrend = $derived((quality?.bug_total ?? 0) > 0);
  // 趋势图点击放大:记录当前放大的图,Modal 里渲染同款更高版本
  let zoomedTrend = $state<'delivery' | 'bug' | null>(null);
  const hasAny = $derived(stageCycle.rows.length > 0 || memberLoad.length > 0 || deliveryTrend.length > 0 || hasQuality);
</script>

{#if forbidden}
  <section class="workspace-card">
    <EmptyState
      title="效能数据仅项目负责人可查看"
      icon="key"
      layout="plain"
    />
  </section>
{:else if loading}
  <LoadingState label="正在加载效能数据…" />
{:else}
  <div class="page-head">
    <div class="meta-row">
      {#if memberLoad.length > 0}<span class="meta-item">{memberLoad.length} 名成员有未完成任务</span>{/if}
      {#if memberLoad.length > 0 && deliveryTrend.length > 0}<span class="sep">·</span>{/if}
      {#if deliveryTrend.length > 0}<span class="meta-item">近 12 周完成 {trendDoneTotal} 项</span>{/if}
    </div>
  </div>

  {#if hasAny}
    <div class="eff-grid">
      {#if stageCycle.rows.length > 0}
        <section class="workspace-card">
          <h2 class="eff-head">周期漏斗 <span class="muted">已完成任务在各列的平均停留（天）</span></h2>
          <div class="cycle-rows">
            {#each stageCycle.rows as row (row.category)}
              {@const days = row.avg_days < 1 ? `${(row.avg_days * 24).toFixed(1)}h` : `${row.avg_days}d`}
              <div class="cycle-row" title="{row.label}：平均停留 {days}（{row.count} 段）">
                <span class="cycle-label">{row.label}</span>
                <span class="cycle-bar"><i class="fill cat-{row.category}" style={`width: ${row.pct}%`}></i></span>
                <span class="cycle-days">{days}</span>
              </div>
            {/each}
          </div>
        </section>
      {/if}
      {#if memberLoad.length > 0}
        <section class="workspace-card">
          <h2 class="eff-head">成员负载 <span class="muted">进行中 · 未完成</span></h2>
          <div class="load-rows">
            {#each memberLoad as m (m.user_id)}
              <div class="load-row" title="{m.name}：进行中 {m.in_progress} · 未完成 {m.open}{m.overdue ? ` · 逾期 ${m.overdue}` : ''}">
                <span class="load-name">{m.name}</span>
                <span class="load-bar" style={`width: ${m.openPct}%`}><i class="active" style={`width: ${m.actShare}%`}></i></span>
                {#if m.overdue > 0}<span class="overdue-badge" title="逾期未完成">{m.overdue} 逾期</span>{:else}<span class="load-nums">{m.in_progress}/{m.open}</span>{/if}
              </div>
            {/each}
          </div>
        </section>
      {/if}
    </div>
    {#if deliveryTrend.length > 0 || showBugTrend}
      <section class="workspace-card trend-card">
        <h2 class="eff-head">趋势 <span class="muted">近 12 周</span></h2>
        <div class="trend-grid">
          {#if deliveryTrend.length > 0}
            <div
              class="trend-section"
              role="button"
              tabindex="0"
              title="点击放大"
              onclick={() => (zoomedTrend = 'delivery')}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); zoomedTrend = 'delivery'; } }}
            >
              <h3 class="q-head">交付</h3>
              {@render deliveryChart()}
            </div>
          {/if}
          {#if showBugTrend && quality}
            <div
              class="trend-section"
              role="button"
              tabindex="0"
              title="点击放大"
              onclick={() => (zoomedTrend = 'bug')}
              onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); zoomedTrend = 'bug'; } }}
            >
              <h3 class="q-head">缺陷 <span class="muted">共 {quality.bug_total} · 已关闭 {bugDonePct}%</span></h3>
              {@render bugChart()}
            </div>
          {:else}
            <div class="trend-section-static">
              <h3 class="q-head">缺陷</h3>
              <p class="q-empty trend-empty">近 12 周无缺陷</p>
            </div>
          {/if}
        </div>
      </section>
    {/if}
    {#if hasQuality && quality}
      <section class="workspace-card quality-card">
        <h2 class="eff-head">交付质量 <span class="muted">缺陷 · 评审 · 返工</span></h2>
        <div class="q-kpis">
          <div class="q-kpi" title="缺陷从提出到关闭的平均时长">
            <span class="q-value">{quality.avg_fix_days != null ? fmtDays(quality.avg_fix_days) : '—'}</span>
            <span class="q-label">缺陷关闭周期</span>
            <span class="q-sub">{quality.fix_sample > 0 ? `${quality.fix_sample} 个缺陷` : '无样本'}</span>
          </div>
          <div class="q-kpi" title="交接首次评审即通过的占比">
            <span class="q-value">{quality.first_pass_rate != null ? `${quality.first_pass_rate}%` : '—'}</span>
            <span class="q-label">首轮通过率</span>
            <span class="q-sub">{quality.handover_reviewed} 张已评审</span>
          </div>
          <div class="q-kpi" title="任务关闭后又重开的占比（全部任务）">
            <span class="q-value">{quality.reopen_rate != null ? `${quality.reopen_rate}%` : '—'}</span>
            <span class="q-label">重开率</span>
            <span class="q-sub">{quality.ever_done} 个曾关闭</span>
          </div>
        </div>
        <div class="q-grid">
          <div class="q-block">
            <h3 class="q-head">关闭结论 <span class="muted">缺陷以什么结论关闭</span></h3>
            {#if resolutionDist.length > 0}
              <div class="cycle-rows">
                {#each resolutionDist as r (r.resolution)}
                  <div class="cycle-row" title="{r.label}：{r.count} 个">
                    <span class="cycle-label">{r.label}</span>
                    <span class="cycle-bar"><i class="fill res-{r.resolution}" style={`width: ${r.pct}%`}></i></span>
                    <span class="cycle-days">{r.count}</span>
                  </div>
                {/each}
              </div>
            {:else}
              <p class="q-empty">还没有带结论的关闭记录</p>
            {/if}
          </div>
          <div class="q-block">
            <h3 class="q-head">按交付单元 <span class="muted">缺陷归属的任务 · 未关闭优先</span></h3>
            {#if quality.by_parent.length > 0}
              <div class="parent-rows">
                {#each quality.by_parent as p (p.parent_id)}
                  <div class="parent-row" title="{p.parent_title}：未关闭 {p.open} · 共 {p.total}">
                    <a class="parent-link" href="/tasks/{p.parent_key}"><span class="parent-key">{p.parent_key}</span> {p.parent_title}</a>
                    <span class="parent-nums">{p.open}<span class="muted"> / {p.total}</span></span>
                  </div>
                {/each}
              </div>
            {:else}
              <p class="q-empty">把缺陷提为任务的子任务即可解锁</p>
            {/if}
            {#if quality.bug_orphan > 0}
              <p class="q-foot">另有 {quality.bug_orphan} 个未挂父任务</p>
            {/if}
          </div>
          <div class="q-block">
            <h3 class="q-head">发现阶段 <span class="muted">缺陷暴露在哪个阶段</span></h3>
            {#if byStage.length > 0}
              <div class="cycle-rows">
                {#each byStage as s (s.stage)}
                  <div class="cycle-row" title="{s.stage}：{s.count} 个">
                    <span class="cycle-label">{s.stage}</span>
                    <span class="cycle-bar"><i class="fill cat-stage" style={`width: ${s.pct}%`}></i></span>
                    <span class="cycle-days">{s.count}</span>
                  </div>
                {/each}
              </div>
            {:else}
              <p class="q-empty">把缺陷提为阶段链任务的子任务即可解锁</p>
            {/if}
          </div>
        </div>
      </section>
    {/if}
  {:else}
    <section class="workspace-card">
      <EmptyState title="还没有可统计的效能数据" icon="chart" />
    </section>
  {/if}
{/if}

{#snippet deliveryChart(zoomed = false)}
  <div class="trend-legend">
    <span class="trend-legend-item"><i class="sw created"></i>新增</span>
    <span class="trend-legend-item"><i class="sw done"></i>完成</span>
  </div>
  <div class="trend-chart" class:trend-zoomed={zoomed}>
    {#each deliveryTrend as t (t.week_start)}
      <div class="trend-bar" title="{t.label}：新增 {t.created} · 完成 {t.done}">
        <div class="trend-bars">
          <i class="bar created" style={`height: ${t.createdPct}%`}></i>
          <i class="bar done" style={`height: ${t.donePct}%`}></i>
        </div>
        <span class="trend-label">{t.label}</span>
      </div>
    {/each}
  </div>
{/snippet}

{#snippet bugChart(zoomed = false)}
  <div class="trend-legend">
    <span class="trend-legend-item"><i class="sw opened"></i>新增</span>
    <span class="trend-legend-item"><i class="sw closed"></i>关闭</span>
  </div>
  <div class="trend-chart" class:trend-zoomed={zoomed}>
    {#each bugTrend as t (t.week_start)}
      <div class="trend-bar" title="{t.label}：新增 {t.opened} · 关闭 {t.closed}">
        <div class="trend-bars">
          <i class="bar opened" style={`height: ${t.openedPct}%`}></i>
          <i class="bar closed" style={`height: ${t.closedPct}%`}></i>
        </div>
        <span class="trend-label">{t.label}</span>
      </div>
    {/each}
  </div>
{/snippet}

<Modal
  open={zoomedTrend !== null}
  title={zoomedTrend === 'delivery' ? '交付趋势 · 近 12 周' : '缺陷趋势 · 近 12 周'}
  width={920}
  onClose={() => (zoomedTrend = null)}
>
  {#if zoomedTrend === 'delivery'}
    {@render deliveryChart(true)}
  {:else if zoomedTrend === 'bug'}
    {@render bugChart(true)}
  {/if}
</Modal>

<style>
  .eff-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 18px; margin-bottom: 18px; }
  .eff-head { margin: 0 0 12px; font-size: 14px; font-weight: 600; color: var(--color-text); }
  .eff-head .muted { font-weight: 400; font-size: 12px; color: var(--color-text-muted); }
  .cycle-rows, .load-rows { display: grid; gap: 8px; }
  .cycle-row { display: grid; grid-template-columns: 52px minmax(0, 1fr) 44px; align-items: center; gap: 10px; }
  .cycle-label { font-size: 12.5px; color: var(--color-text-secondary); }
  .cycle-bar { height: 14px; border-radius: 999px; background: var(--color-surface-sunken); overflow: hidden; display: flex; }
  .cycle-bar .fill { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); }
  .cycle-bar .fill.cat-todo { background: var(--color-text-muted); }
  .cycle-bar .fill.cat-review { background: var(--color-warning); }
  .cycle-days { text-align: right; font-size: 12px; color: var(--color-text); font-family: var(--font-mono); }
  .load-row { display: grid; grid-template-columns: minmax(64px, 1fr) minmax(120px, 1.6fr) auto; align-items: center; gap: 10px; }
  .load-name { font-size: 12.5px; color: var(--color-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .load-bar { position: relative; display: block; height: 14px; border-radius: 999px; background: color-mix(in srgb, var(--color-primary) 22%, transparent); overflow: hidden; }
  .load-bar .active { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); }
  .load-nums { font-size: 12px; color: var(--color-text-muted); font-family: var(--font-mono); white-space: nowrap; }
  .overdue-badge { font-size: 11px; padding: 1px 8px; border-radius: 999px; color: var(--color-danger); background: color-mix(in srgb, var(--color-danger) 12%, transparent); white-space: nowrap; }
  /* 趋势卡:交付/缺陷两组 12 周双柱左右排布(窄屏自动换行),点击弹窗放大 */
  .trend-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(380px, 1fr)); gap: 20px; }
  .trend-section { cursor: zoom-in; border-radius: 10px; padding: 6px; margin: -6px; }
  .trend-section:hover { background: var(--color-hover); }
  .trend-section:focus-visible { outline: 2px solid var(--color-primary); outline-offset: 2px; }
  .trend-zoomed { height: 320px; }
  .trend-empty { height: 160px; display: grid; place-items: center; padding: 0; }
  .trend-chart { display: flex; align-items: flex-end; gap: 4px; height: 160px; padding: 0 2px; border-bottom: 1px solid var(--color-border); }
  .trend-bar { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; gap: 6px; height: 100%; }
  .trend-bars { flex: 1; width: 100%; display: flex; align-items: flex-end; justify-content: center; gap: 2px; }
  .trend-bars .bar { display: block; width: 34%; max-width: 12px; min-height: 0; border-radius: 3px 3px 0 0; }
  /* 图例色块与柱子颜色合并选择器,保持单一来源 */
  .trend-legend { display: flex; align-items: center; gap: 14px; margin: 0 0 8px 2px; }
  .trend-legend-item { display: inline-flex; align-items: center; gap: 5px; font-size: 11.5px; color: var(--color-text-muted); }
  .trend-legend .sw { display: inline-block; width: 10px; height: 10px; border-radius: 3px; }
  .trend-bars .bar.created, .trend-legend .sw.created { background: color-mix(in srgb, var(--color-primary) 32%, transparent); }
  .trend-bars .bar.done, .trend-legend .sw.done { background: var(--color-primary); }
  .trend-label { flex: none; font-size: 10.5px; color: var(--color-text-muted); white-space: nowrap; transform: rotate(-45deg); transform-origin: top left; margin-left: 10px; }
  /* 交付质量卡:KPI 行 + 三块分布(结论/交付单元/阶段);缺陷趋势在上方的趋势卡里 */
  .trend-card, .quality-card { margin-bottom: 18px; }
  .q-kpis { display: grid; grid-template-columns: repeat(auto-fit, minmax(140px, 1fr)); gap: 12px; margin-bottom: 16px; }
  .q-kpi { display: flex; flex-direction: column; gap: 2px; padding: 10px 12px; border-radius: 10px; background: var(--color-surface-sunken); min-width: 0; }
  .q-value { font-size: 20px; font-weight: 600; font-family: var(--font-mono); color: var(--color-text); }
  .q-label { font-size: 12px; color: var(--color-text-secondary); }
  .q-sub { font-size: 11px; color: var(--color-text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .q-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 18px; }
  .q-block { min-width: 0; }
  .q-head { margin: 0 0 10px; font-size: 13px; font-weight: 600; color: var(--color-text); }
  .q-head .muted { font-weight: 400; font-size: 11.5px; color: var(--color-text-muted); }
  .q-empty { margin: 0; padding: 18px 12px; font-size: 12.5px; color: var(--color-text-muted); text-align: center; border: 1px dashed var(--color-border); border-radius: 10px; }
  .q-foot { margin: 8px 0 0; font-size: 11.5px; color: var(--color-text-muted); }
  /* 缺陷趋势:新增 danger 浅 / 关闭 primary 深(与交付趋势的浅深配对一致) */
  .trend-bars .bar.opened, .trend-legend .sw.opened { background: color-mix(in srgb, var(--color-danger) 32%, transparent); }
  .trend-bars .bar.closed, .trend-legend .sw.closed { background: var(--color-primary); }
  /* 关闭结论:fixed 主色 / 暂缓·不予修复 warning / 重复·无法复现 muted */
  .cycle-bar .fill.res-fixed { background: var(--color-primary); }
  .cycle-bar .fill.res-deferred, .cycle-bar .fill.res-wontfix { background: var(--color-warning); }
  .cycle-bar .fill.res-duplicate, .cycle-bar .fill.res-unreproducible { background: var(--color-text-muted); }
  .cycle-bar .fill.cat-stage { background: var(--color-primary); }
  /* 阶段名可能较长,超出省略(title 里有全称) */
  .q-block .cycle-label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .parent-rows { display: grid; gap: 6px; }
  .parent-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: 10px; }
  .parent-link { font-size: 12.5px; color: var(--color-text); text-decoration: none; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .parent-link:hover { color: var(--color-primary); }
  .parent-key { font-family: var(--font-mono); font-size: 11.5px; color: var(--color-text-muted); }
  .parent-nums { font-size: 12px; font-family: var(--font-mono); color: var(--color-text); white-space: nowrap; }
  .parent-nums .muted { color: var(--color-text-muted); }
  @media (max-width: 680px) {
    .eff-grid { grid-template-columns: 1fr; }
    .load-row { grid-template-columns: 1fr; }
  }
</style>
