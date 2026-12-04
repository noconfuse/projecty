<script lang="ts">
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import AuditDetailModal from '$lib/components/audit/AuditDetailModal.svelte';
  import { humanizeAction, humanizeSummary, targetSummary } from '$lib/components/audit/action-labels';
  import type { OperationLog, ApiKeyView } from '$lib/api/types';

  // —— Props: 由页面传入已经加载好的 logs + api keys ——
  // ⚠️ 2026-10-01:这两个 props 原来是可选的,不传时组件会自己拉一份
  //   (audit 接口写死 requestSource=mcp + 我的 api key 列表),并自带分页
  //   和「加载更多」。全仓唯一的调用点是 audit 页(routes/(app)/audit,2026-10-02 前
  //   叫 settings/audit-logs)的「最近 Agent 活动」tab,
  //   它**两个都传**,那条自加载分支从来没被走到过 —— 已整条删除,改成必传。
  //   别再把它加回来:数据源统一由页面持有,本组件只负责渲染。 ——
  //
  // ⚠️ 2026-10-03 滚动加载:页面改成按页拉(每页 50),滚到底时由本组件**通知**页面去拉下一页。
  //   注意这跟上面那条禁令不冲突 —— 本组件依然不发请求、不持有分页状态,
  //   只是多了一个「哨兵进了视口 → 调 onloadmore()」的纯事件出口。
  let {
    logs,
    activeApiKeys,
    total = 0,
    hasMore = false,
    loading = false,
    onloadmore,
    timeWindow,
    timeWindowOptions,
    ontimewindowchange,
  }: {
    logs: OperationLog[];
    activeApiKeys: ApiKeyView[];
    /** 服务端返回的**总数**(仅用于底部「已加载全部 N 条」;0 = 未知 / 不适用) */
    total?: number;
    /** 还有没有下一页(页面传;false 时不再触发 onloadmore) */
    hasMore?: boolean;
    /** 页面是否正在拉下一页(用于显示「正在加载更多…」) */
    loading?: boolean;
    /** 滚到底时调用 —— 页面据此拉下一页并 append。本组件不参与取数 */
    onloadmore?: () => void;
    /** 当前时间窗取值(如 '' / '24h' / '7d');展示用,过滤在服务端做 */
    timeWindow: string;
    /** 时间窗下拉的选项(页面给,含「全部时间」) */
    timeWindowOptions: { value: string; label: string }[];
    /** 时间窗切换 —— 页面据此作废在途请求、清空重拉。本组件不参与取数 */
    ontimewindowchange?: (value: string) => void;
  } = $props();

  // —— 筛选状态 ——
  // ⚠️ 时间范围筛选的教训(2026-10-02 摘、2026-10-04 加回):
  //   旧版「今日/本周/全部」是在**已加载的 N 条**里再切一刀 —— 筛选器承诺了给不了的口径,已摘。
  //   现在 admin_logs 接口有了真正的 since/until 参数(backend audit/service.rs AuditQuery),
  //   时间窗下拉才加回来:切换由页面整体重拉(传 since),不是在本组件里切已加载数据。
  //   别再退回客户端过滤的老路 —— 那还是同一个假口径。
  let selectedGroupKey = $state('');

  // —— 详情弹层 ——
  let detailOpen = $state(false);
  let activeLog = $state<OperationLog | null>(null);

  // —— 辅助 ——
  const formatDay = (v: string) => new Date(v).toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' });
  const formatClock = (v: string) => new Date(v).toLocaleTimeString('zh-CN', { hour12: false });
  const formatMillisecond = (v: string) => {
    const d = new Date(v);
    return `${formatClock(v)}.${String(d.getMilliseconds()).padStart(3, '0')}`;
  };
  const truncate = (s: unknown, len = 80) => {
    if (s == null) return '';
    const str = typeof s === 'string' ? s : JSON.stringify(s);
    return str.length > len ? str.slice(0, len) + '…' : str;
  };
  // targetSummary / humanizeAction / resultSummary 统一收口在 audit/action-labels.ts
  // （四处渲染共用一份映射；resultSummary 即共享的 humanizeSummary）
  const resultSummary = humanizeSummary;

  // —— 完整 Agent 身份 ——
  type AgentIdentity = {
    groupKey: string;
    agent_name: string;
    agent_model: string;
    actor_name: string | null;
    key_prefix: string;
    api_key_id: string | null;
  };

  function extractAgentIdentities(logs: OperationLog[], keyPrefixMap: Map<string, string>): AgentIdentity[] {
    const seen = new Map<string, AgentIdentity>();
    for (const log of logs) {
      const name = log.agent_info?.name || 'unknown';
      const model = log.agent_info?.model || '';
      const gk = `${log.api_key_id || 'none'}::${name}::${model}`;
      if (!seen.has(gk)) {
        seen.set(gk, {
          groupKey: gk,
          agent_name: name,
          agent_model: model,
          actor_name: log.actor_name,
          key_prefix: log.api_key_id ? (keyPrefixMap.get(log.api_key_id) || '') : '',
          api_key_id: log.api_key_id,
        });
      }
    }
    return [...seen.values()];
  }

  // —— keyPrefix Map ——
  const keyPrefixMap = $derived(new Map(activeApiKeys.map((k) => [k.id, k.key_prefix] as const)));

  // —— 从最终数据源派生 identities ——
  const agentIdentities = $derived.by(() => extractAgentIdentities(logs, keyPrefixMap));

  // —— 下拉选项 ——
  const agentOptions = $derived.by(() => [
    { value: '', label: '全部 Agent' },
    ...agentIdentities.map((id) => ({
      value: id.groupKey,
      label: `${id.agent_name}${id.agent_model ? '/' + id.agent_model : ''}${id.actor_name ? ' · ' + id.actor_name : ''}${id.key_prefix ? ' · ' + (id.key_prefix.length > 14 ? id.key_prefix.slice(0, 14) + '…' : id.key_prefix) : ''}`,
    })),
  ]);

  // —— 给单条 log 找到 identity ——
  function getIdentity(log: OperationLog): AgentIdentity | null {
    const name = log.agent_info?.name || 'unknown';
    const model = log.agent_info?.model || '';
    const gk = `${log.api_key_id || 'none'}::${name}::${model}`;
    return agentIdentities.find((i) => i.groupKey === gk) ?? null;
  }

  // —— 筛选后的日志(只按 Agent 过滤;时间窗由页面在服务端过滤后传入,不在这里切) ——
  const filteredLogs = $derived.by(() => {
    return logs
      .filter((l) => !selectedGroupKey || (() => {
        const name = l.agent_info?.name || 'unknown';
        const model = l.agent_info?.model || '';
        const gk = `${l.api_key_id || 'none'}::${name}::${model}`;
        return gk === selectedGroupKey;
      })())
      .sort((a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime());
  });

  // —— 按日期分组 ——
  const groupedLogs = $derived.by(() => {
    const groups = new Map<string, OperationLog[]>();
    filteredLogs.forEach((l) => {
      const day = formatDay(l.created_at);
      if (!groups.has(day)) groups.set(day, []);
      groups.get(day)!.push(l);
    });
    const result: { day: string; items: OperationLog[] }[] = [];
    groups.forEach((items, day) => {
      result.push({ day, items: [...items].reverse() });
    });
    result.sort((a, b) => new Date(b.day).getTime() - new Date(a.day).getTime());
    return result;
  });

  // —— 统计 ——
  // ⚠️ 2026-10-03 口径修正:时间线改成滚动加载后,这几张卡的分母是**已加载**的行,
  //   不再是「全部」。所以第一张卡的标签从「总调用」改成「已加载」——
  //   否则它会把「已经翻到的条数」说成总数(真正的总数是页面传进来的 total,不在这儿)。
  //   成功 / 失败与它同源(分母一致,自洽);「活跃身份」同样只覆盖已加载的行,
  //   会随着继续滚动而变多 —— 这是滚动加载的固有性质,不是 bug。
  const loadedCalls = $derived(filteredLogs.length);
  const successCalls = $derived(filteredLogs.filter((l) => {
    if (l.diff) return true;
    return !/失败|error|40\d|50\d/i.test(l.summary);
  }).length);
  const failedCalls = $derived(loadedCalls - successCalls);

  // —— 判断来源颜色 ——
  const sourceColor = (source: string | undefined): 'mcp' | 'openapi' | 'system' | 'web' => {
    if (source === 'mcp') return 'mcp';
    if (source === 'openapi') return 'openapi';
    if (source === 'system') return 'system';
    return 'web';
  };

  function openDetail(log: OperationLog) {
    activeLog = log;
    detailOpen = true;
  }

  // —— 滚动加载哨兵 ——
  // 本组件**不持有数据源、不发请求**:只负责把「哨兵进了视口」这件事通过 onloadmore 通知页面。
  // 页面拉回下一页 → append 进 logs → 重新流下来 → 哨兵被推到视口外,循环继续。
  // ⚠️ root 用默认视口(null):本组件没有自己的滚动容器(整个页面在滚,见 .agent-traces 的样式),
  //    传 root: 某个元素反而可能永远不触发。
  // ⚠️ rootMargin 240px = 「离底还有 240px 就开始拉」,让下一页在用户真滚到底之前就位。
  let sentinel = $state<HTMLDivElement | null>(null);
  $effect(() => {
    const el = sentinel;
    // ⚠️⚠️ 这一句不只是「和模板对齐」—— 它是这个 effect 的**依赖来源**。
    //   IntersectionObserver 只在相交比例**跨越阈值**时回调。若某一页追加进来的行
    //   被 Agent 下拉全部挡掉,DOM 高度不变、哨兵始终在视口内,比例从头到尾没跨过 0,
    //   于是**一次回调都不会有** —— 滚动加载就此卡死,用户卡在「该 Agent 近期没有操作」上,
    //   而后面的数据其实是有的(landing 页踩过同一个坑,见那边 onScroll 的「跳过」兜底)。
    //   读 filteredLogs.length 让每次 append 都重建观察器;重建时的首次回调会把这种情况解开。
    const rendered = filteredLogs.length > 0 || hasMore;
    if (!rendered || !el || !hasMore || !onloadmore) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) onloadmore();
      },
      { rootMargin: '240px' },
    );
    observer.observe(el);
    return () => observer.disconnect();
  });
</script>

<div class="agent-traces">
  <!-- 统计卡片 —— 放在筛选条**上方**,顺序与「审计列表」tab 对齐(那边也是「统计卡 → 筛选行」)。
       ⚠️ 但这里和列表 tab 有个本质差别:列表的统计卡是**页面级**的(故意和关键词/来源解耦),
       本组件的三个数字里「已加载 / 成功失败」是从 filteredLogs 派生的 —— **会跟着下面那条
       筛选条变**(Agent);只有「活跃身份」取自已加载的 logs、不跟筛选走。
       (「已加载」这个标签是 2026-10-03 改的:时间线改成滚动加载后,它不再等于「总数」,
        真正的总数在页面手上。见下面统计那段注释。)
       所以改下面的下拉,上面的数字会动。这是有意接受的,别据此把它挪回筛选条下面。 -->
  <div class="stats-grid">
    <div class="mini-stat">
      <div class="mini-label">已加载</div>
      <div class="mini-value">{loadedCalls}</div>
    </div>
    <div class="mini-stat">
      <div class="mini-label">成功 / 失败</div>
      <div class="mini-value">{`${successCalls} / ${failedCalls}`}</div>
    </div>
    <div class="mini-stat">
      <div class="mini-label">活跃身份</div>
      <div class="mini-value">{agentIdentities.length}</div>
    </div>
  </div>

  <!-- 筛选条:直接用全局 .filter-bar(无边框平铺 + gap 8px),与其它页同构。
       ⚠️ 2026-10-01 收口:这里原来是**卡片式**的(padding + 边框 + surface 底 + gap 16px),
       理由写的是「本组件整体是卡片面板,筛选条跟着走卡片语言」;用户明确说
       「筛选项样式和其他地方不统一」,已改回全局款。别再变回卡片。
       ⚠️ 也**不要**给行内控件加文字标签 —— 全仓筛选行都是「若干无标签下拉」,
       靠下拉自身文案表意(显示「全部 Agent」);下拉带 aria-label,无障碍不依赖可见标签。
       宽度交给全局 `.filter-bar > button.dd-trigger.boxed`(flex:1 1 116px + max-width:200px)。 -->
  <div class="filter-bar">
    <Dropdown
      value={selectedGroupKey}
      options={agentOptions}
      ariaLabel="按 Agent 筛选"
      class="boxed"
      onselect={(value) => (selectedGroupKey = value)}
    />
    <Dropdown
      value={timeWindow}
      options={timeWindowOptions}
      ariaLabel="按时间范围筛选"
      class="boxed"
      onselect={(value) => ontimewindowchange?.(value)}
    />
  </div>

  <!-- 时间线 -->
  {#if filteredLogs.length === 0 && loading && logs.length === 0}
    <!-- 首次进这个 tab、第一页还在路上 —— 这时候说「近期没有 Agent 操作记录」是假话。 -->
    <LoadingState label="正在加载 Agent 活动…" />
  {:else if filteredLogs.length === 0}
    <EmptyState
      icon="log"
      title={selectedGroupKey ? '该 Agent 近期没有操作' : '近期没有 Agent 操作记录'}
    />
  {:else}
    <section class="timeline">
      {#each groupedLogs as group, gi}
        <div class="day-group">
          <div class="day-header">
            <span class="day-line"></span>
            <span class="day-label">{group.day}</span>
            <span class="day-count">{group.items.length} 次</span>
          </div>
          <div class="day-body">
            {#each group.items as log, li}
              {@const ident = getIdentity(log)}
              <div class="timeline-item">
                <!-- 左侧时间线竖线 + dot -->
                <div class="timeline-line">
                  {#if li !== 0 || gi !== 0}
                    <span class="line-connector"></span>
                  {/if}
                  <span class="timeline-dot" class:mcp={sourceColor(log.request_source) === 'mcp'} class:openapi={sourceColor(log.request_source) === 'openapi'} class:system={sourceColor(log.request_source) === 'system'} class:web={sourceColor(log.request_source) === 'web'}></span>
                  {#if li < group.items.length - 1}
                    <span class="line-down"></span>
                  {:else if gi < groupedLogs.length - 1}
                    <span class="line-down"></span>
                  {/if}
                </div>

                <!-- 右侧内容 -->
                <div class="item-content">
                  <div class="item-header">
                    <span class="item-tag" class:mcp={sourceColor(log.request_source) === 'mcp'} class:openapi={sourceColor(log.request_source) === 'openapi'} class:system={sourceColor(log.request_source) === 'system'} class:web={sourceColor(log.request_source) === 'web'}>[{log.request_source || 'web'}]</span>
                    <span class="item-action">
                      <span class="action-icon"><Icon name={humanizeAction(log).icon} size={12} /></span>
                      <span class="action-text">{humanizeAction(log).text}</span>
                      {#if humanizeAction(log).transition && humanizeAction(log).from && humanizeAction(log).to && humanizeAction(log).from !== humanizeAction(log).to}
                        <span class="status-flow">{humanizeAction(log).from} → {humanizeAction(log).to}</span>
                      {/if}
                    </span>
                    <span class="item-target">{targetSummary(log)}</span>
                    <span class="item-status">
                      {#if log.review_status === 'flagged'}
                        <span class="status-warn">flagged</span>
                      {:else if log.diff}
                        <span class="status-ok">已变更</span>
                      {:else if /失败|error/i.test(log.summary)}
                        <span class="status-warn">可能失败</span>
                      {:else}
                        <span class="status-unknown">·</span>
                      {/if}
                    </span>
                  </div>

                  <!-- Agent 完整身份 -->
                  {#if ident}
                    <div class="item-identity">
                      <Icon name="bot" size={12} /> <span class="ident-name">{ident.agent_name}{ident.agent_model ? `/${ident.agent_model}` : ''}</span>
                      {#if ident.actor_name}<span class="ident-sep">·</span><span class="ident-actor">{ident.actor_name}</span>{/if}
                      {#if ident.key_prefix}<span class="ident-sep">·</span><code class="ident-prefix">{ident.key_prefix.length > 16 ? ident.key_prefix.slice(0, 16) + '…' : ident.key_prefix}</code>{/if}
                    </div>
                  {:else if log.agent_info?.name}
                    <div class="item-identity"><Icon name="bot" size={12} /> {log.agent_info.name}</div>
                  {/if}

                  {#if log.input_snapshot}
                    <div class="item-intent">
                      <span class="intent-label">意图:</span>
                      <code class="intent-preview">{truncate(log.input_snapshot, 80)}</code>
                    </div>
                  {/if}
                  <div class="item-summary">
                    <span class="summary-label">结果:</span>
                    <span class="summary-text">{truncate(resultSummary(log), 120)}</span>
                  </div>
                  <div class="item-footer">
                    <span class="item-time mono">{formatMillisecond(log.created_at)}</span>
                    <button class="btn-link" type="button" onclick={() => openDetail(log)}>查看详情</button>
                  </div>
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/each}
    </section>
  {/if}

  <!-- 滚动加载:哨兵 + 状态行。
       ⚠️ 这一块放在上面 {#if filteredLogs.length === 0} **外面**,是必须的:
       按 Agent 筛选后若「已加载的这批里一条都不匹配」,上面的分支会渲染 EmptyState ——
       哨兵要是也在那个分支里,它就压根不在 DOM 上,于是永远拉不到下一页,
       用户会卡在「该 Agent 近期没有操作」上,而更早的数据其实是有的。
       放在外面:空态一出现,哨兵(在视口内)立刻触发下一页,自己把状态解开。
       ⚠️ 整块只在「还有下一页 / 已经有内容」时渲染 —— 空且到底时不留一行废话。
       ⚠️ 这个条件必须和上面 effect 里的 `rendered` 逐字一致（两处改一处 = 哨兵失联）。 -->
  {#if hasMore || filteredLogs.length > 0}
    <div class="load-more" bind:this={sentinel}>
      {#if loading}
        <span class="load-hint">正在加载更多…</span>
      {:else if hasMore}
        <span class="load-hint">向下滚动加载更多</span>
      {:else}
        <!-- total 是「不带 Agent 筛选」的服务端总数;按 Agent 筛选时口径对不上,就不报数字。 -->
        <span class="load-hint">已加载全部{!selectedGroupKey && total > 0 ? ` ${total} 条` : ''}</span>
      {/if}
    </div>
  {/if}

  <AuditDetailModal open={detailOpen} log={activeLog} onClose={() => { detailOpen = false; }} />
</div>

<style>
  .agent-traces { display: grid; gap: 16px; }

  /* 筛选条已收口成全局 .filter-bar(见模板注释),这里不再有本地的 .filter-bar 皮肤,
     也不需要 .filter-group / .filter-label。
     ⚠️ 记一笔原来那两条宽度规则为什么能删:当时下拉被 `.filter-group` 包着,
     而全局的 `.filter-bar > button.dd-trigger.boxed` 是**子代**选择器 —— 够不到孙子,
     所以宽度只能自己钉(`.filter-group :global(.dd-trigger.agent-filter) { width: 200px }`)。
     现在下拉是 .filter-bar 的直接子项,全局那条正好命中(flex:1 1 116px + max-width:200px),
     两个下拉稳定 200px、不随选中项文案抖动,于是本地宽度规则整条删掉 ——
     少一处需要和全局保持同步的地方。 */
  /* .agent-traces 是 gap:16px 的 grid,而全局 .filter-bar 自带 margin-bottom:10px,
     两者会叠加成 26px(其它页的 .filter-bar 是页面级块级子项,不存在这个问题)。
     归零,让这一行的间距回到组件自己的 16px 节奏。 */
  .filter-bar { margin-bottom: 0; }

  .stats-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 14px; }
  @media (max-width: 768px) { .stats-grid { grid-template-columns: 1fr 1fr; } }
  @media (max-width: 480px) { .stats-grid { grid-template-columns: 1fr; } }

  .mini-stat {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    padding: 10px 14px;
    display: grid; gap: 2px;
  }
  .mini-label { font-size: 11px; color: var(--color-text-muted); }
  .mini-value { font-size: 18px; font-weight: 600; color: var(--color-text); font-variant-numeric: tabular-nums; }

  /* —— 时间线 —— */
  .timeline { display: grid; gap: 0; }
  .day-group { display: grid; }
  .day-header {
    display: flex; align-items: center; gap: 10px;
    padding: 14px 14px 6px;
    position: sticky; top: 0;
    background: var(--color-surface);
    z-index: 1;
  }
  .day-line {
    flex: 1; height: 1px;
    background: linear-gradient(to right, var(--color-border), transparent);
  }
  .day-label { font-size: 12px; font-weight: 600; color: var(--color-text-secondary); letter-spacing: 0.02em; }
  .day-count { font-size: 11px; color: var(--color-text-muted); }
  .day-body {
    padding: 0 14px 10px 14px;
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    margin-bottom: 6px;
  }

  .timeline-item { display: grid; grid-template-columns: 28px 1fr; gap: 12px; padding: 8px 0; }
  .timeline-line { position: relative; display: flex; flex-direction: column; align-items: center; height: 100%; }
  .timeline-dot {
    width: 10px; height: 10px; border-radius: 999px;
    flex: none; margin-top: 4px; position: relative; z-index: 2;
  }
  /* 来源色 = 审计列表页 `request-source-badge` 同一套 token：mcp 用主色（暖琥珀），
     openapi 警告色，system 成功色，web 灰。此前 mcp 硬编码 #6236ff（紫蓝，野生色，
     不在 tokens.css 里），而审计页几乎所有活动都来自 mcp —— 整条时间线读起来是一列
     蓝紫点，和暖纸色的主色系没有一点关系，也和列表页的来源徽章对不上。 */
  .timeline-dot.mcp     { background: var(--color-primary);    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-primary) 22%, transparent); }
  .timeline-dot.openapi { background: var(--color-warning);    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-warning) 22%, transparent); }
  .timeline-dot.system  { background: var(--color-success);    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-success) 22%, transparent); }
  .timeline-dot.web     { background: var(--color-text-muted); box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-text-muted) 22%, transparent); }

  .line-down { width: 2px; flex: 1; min-height: 18px; background: var(--color-border); }
  .line-connector { display: none; }

  .item-content { display: grid; gap: 4px; padding-bottom: 12px; border-bottom: 1px dashed var(--color-border-weak); }
  .day-body > .timeline-item:last-child .item-content { border-bottom: 0; padding-bottom: 2px; }

  .item-header { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 12px; }
  .item-tag {
    display: inline-block; padding: 1px 6px; border-radius: var(--radius-sm);
    font-family: var(--font-mono); font-size: 11px; text-transform: lowercase;
  }
  .item-tag.mcp     { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .item-tag.openapi { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .item-tag.system  { background: color-mix(in srgb, var(--color-success) 16%, transparent); color: var(--color-success); }
  .item-tag.web     { background: var(--color-surface-sunken); color: var(--color-text-muted); border: 1px solid var(--color-border-weak); }
  .item-action { display: flex; align-items: center; gap: 4px; font-size: 12px; color: var(--color-text); }
  .action-icon { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .action-text { font-weight: 500; }
  .status-flow { font-size: 11px; color: var(--color-text-muted); }
  .item-target { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }
  .item-status { margin-left: auto; font-size: 11px; }
  .status-ok { color: #3d9a6c; }
  .status-warn { color: #cf5a33; }
  .status-unknown { color: var(--color-text-muted); opacity: 0.5; }

  /* —— Agent 身份行 —— */
  .item-identity {
    font-size: 11px; color: var(--color-text-secondary);
    background: var(--color-surface-sunken);
    padding: 3px 8px; border-radius: var(--radius-sm);
    display: flex; align-items: center; gap: 2px; flex-wrap: wrap;
  }
  .ident-name { font-weight: 500; color: var(--color-primary-strong); }
  .ident-sep { color: var(--color-text-muted); margin: 0 2px; }
  .ident-actor { color: var(--color-text-muted); }
  .ident-prefix {
    font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted);
    background: transparent;
  }

  .item-intent { font-size: 11px; display: flex; gap: 4px; align-items: baseline; }
  .intent-label { color: var(--color-text-muted); flex: none; }
  .intent-preview {
    font-family: var(--font-mono); color: var(--color-text-secondary);
    background: var(--color-surface-sunken);
    padding: 2px 6px; border-radius: var(--radius-sm);
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 100%;
  }

  .item-summary { font-size: 11px; display: flex; gap: 4px; }
  .summary-label { color: var(--color-text-muted); flex: none; }
  .summary-text { color: var(--color-text-secondary); }

  .item-footer { display: flex; align-items: center; justify-content: space-between; padding-top: 4px; }
  .item-time { font-size: 11px; color: var(--color-text-muted); }
  .mono { font-family: var(--font-mono); }
  .btn-link {
    background: none; border: 0; padding: 0;
    color: var(--color-primary-strong); font-size: 11px; cursor: pointer;
    font-family: var(--font-ui);
  }
  .btn-link:hover { text-decoration: underline; }

  /* —— 滚动加载 —— */
  .load-more { display: flex; justify-content: center; padding: 4px 0 2px; }
  .load-hint { font-size: 11px; color: var(--color-text-muted); }

</style>
