<script lang="ts">
  // L2 高危变更审批队列面板：无人值守 Agent（开启审批开关的 API Key）改任务负责人/截止时间/预估工时
  // 会挂单，批准后才落库。可见范围 = 我发起的 ∪ 我管理的项目（超管全量）。
  // 原独立 /approvals 页，2026-10-14 收进通知中心「待审批」tab —— 审批请求本质是「可操作的通知」，
  // 低频消息驱动的队列不配占工作台菜单位；通知深链和 /approvals 旧链接都重定向到这里。
  //
  // 2026-10-25：批准改成字段级判冲突后，同一任务会堆出多张单（改排期那类）。
  // 这里按任务归并；基线已失效的单折叠起来，避免一屏全是批了必然 409 的旧单。
  import { approvePendingChange, listPendingChanges, rejectPendingChange } from '$lib/api/pending_changes';
  import type { PendingChangeView } from '$lib/api/types';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';

  export type ApprovalFilter = 'pending' | 'all';

  // filter 由页面（通知页）持有：分段切换渲染在页头 meta 行（与消息流的「全部/未读」同位），
  // 保证两个页面级 tab 下页头结构完全一致、tab 位置不跳动。
  let { filter = $bindable('pending') }: { filter?: ApprovalFilter } = $props();

  let items = $state<PendingChangeView[]>([]);
  let loading = $state(true);
  let actingId = $state('');

  // 拒绝弹窗（拒绝原因会写进给发起人的通知）
  let rejectTarget = $state<PendingChangeView | null>(null);
  let rejectNote = $state('');
  let rejecting = $state(false);

  // 失效单折叠状态 + 批量清理弹窗
  let expandedInvalid = $state<Record<string, boolean>>({});
  let cleanupTarget = $state<TaskGroup | null>(null);
  let cleaning = $state(false);

  type TaskGroup = {
    task_id: string;
    task_key: string;
    task_title: string;
    /** 还能批的待审批单 */
    live: PendingChangeView[];
    /** 待审批但基线已失效（批准必然 409） */
    invalid: PendingChangeView[];
    /** 已处理 / 已过期 / 已被取代（仅「全部」视图可见） */
    resolved: PendingChangeView[];
  };

  const statusMeta: Record<string, { label: string; cls: string }> = {
    pending: { label: '待审批', cls: 'st-pending' },
    approved: { label: '已批准', cls: 'st-approved' },
    rejected: { label: '已拒绝', cls: 'st-rejected' },
    expired: { label: '已过期', cls: 'st-expired' },
    superseded: { label: '已被取代', cls: 'st-superseded' },
    cancelled: { label: '已作废', cls: 'st-cancelled' }
  };

  function isInvalid(item: PendingChangeView): boolean {
    return item.status === 'pending' && (item.conflict_fields.length > 0 || item.stale_snapshot);
  }

  function invalidReason(item: PendingChangeView): string {
    if (item.conflict_fields.length) return `这些字段挂单后已被修改：${item.conflict_fields.join('、')}，批准会覆盖他人改动。`;
    return '任务在挂单后已被修改，这张单的旧快照已失效。';
  }

  function statusOf(item: PendingChangeView) {
    if (isInvalid(item)) return { label: '待审批 · 已失效', cls: 'st-stale' };
    return statusMeta[item.status] ?? { label: item.status, cls: '' };
  }

  // API 已按 created_at 倒序返回，Map 的插入顺序即分组顺序。
  const groups = $derived.by(() => {
    const map = new Map<string, TaskGroup>();
    for (const item of items) {
      let group = map.get(item.task_id);
      if (!group) {
        group = { task_id: item.task_id, task_key: item.task_key, task_title: item.task_title, live: [], invalid: [], resolved: [] };
        map.set(item.task_id, group);
      }
      if (item.status !== 'pending') group.resolved.push(item);
      else if (isInvalid(item)) group.invalid.push(item);
      else group.live.push(item);
    }
    return [...map.values()];
  });

  async function load() {
    loading = true;
    try {
      items = (await listPendingChanges(filter)).data.items;
    } catch (error) {
      toastErr(error, '加载失败');
    } finally {
      loading = false;
    }
  }

  async function approve(item: PendingChangeView) {
    actingId = item.id;
    try {
      await approvePendingChange(item.id);
      toast.success(`已批准，变更已生效（${item.task_key}）`);
      await load();
    } catch (error) {
      toastErr(error, '批准失败');
      await load(); // 409（任务已被改过）等场景刷新列表拿最新状态
    } finally {
      actingId = '';
    }
  }

  function openReject(item: PendingChangeView) {
    rejectTarget = item;
    rejectNote = '';
  }

  async function confirmReject() {
    if (!rejectTarget) return;
    rejecting = true;
    try {
      await rejectPendingChange(rejectTarget.id, rejectNote.trim() || undefined);
      toast.success(`已拒绝（${rejectTarget.task_key}）`);
      rejectTarget = null;
      await load();
    } catch (error) {
      toastErr(error, '拒绝失败');
    } finally {
      rejecting = false;
    }
  }

  async function confirmCleanup() {
    if (!cleanupTarget) return;
    const target = cleanupTarget;
    cleaning = true;
    let failed = 0;
    for (const item of target.invalid) {
      try {
        await rejectPendingChange(item.id, '任务字段在挂单后已被修改，审批单基线失效，自动清理');
      } catch {
        failed += 1;
      }
    }
    cleaning = false;
    cleanupTarget = null;
    if (failed) toast.error(`${failed} 张失效单清理失败，请刷新后重试`);
    else toast.success(`已清理 ${target.invalid.length} 张失效单`);
    await load();
  }

  function toggleInvalid(taskId: string) {
    expandedInvalid[taskId] = !expandedInvalid[taskId];
  }

  function formatDate(value: string | null): string {
    if (!value) return '—';
    return new Date(value).toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
  }

  // 挂载与 filter 变化统一走这里重拉（替代 onMount + switchFilter）
  $effect(() => {
    filter;
    void load();
  });
</script>

{#snippet card(item: PendingChangeView)}
  {@const st = statusOf(item)}
  {@const invalid = isInvalid(item)}
  <article class="card" class:is-invalid={invalid}>
    <header class="card-head">
      <span class="card-time">{formatDate(item.created_at)}</span>
      <span class="badge {st.cls}">{st.label}</span>
    </header>
    {#if invalid}
      <p class="stale-note">{invalidReason(item)}</p>
    {/if}
    <ul class="diff-list">
      {#each item.items as d}
        <li><span class="diff-label">{d.label}</span><span class="diff-value">{d.value}</span></li>
      {/each}
    </ul>
    <footer class="card-foot">
      <span class="meta">
        {item.requester_name} 发起
        {#if item.status === 'pending'}· {formatDate(item.expires_at)} 过期{/if}
        {#if item.resolver_name}· {item.resolver_name} 处理于 {formatDate(item.resolved_at)}{/if}
        {#if item.resolution_note}· 备注：{item.resolution_note}{/if}
      </span>
      <!-- 失效单**没有任何单条操作**：它永远批不过去，清理由组头那条「全部标记失效」统一做
           （2026-10-26 用户：每张单一个「标记失效」、上面又有一个「全部标记失效」，太乱；
             而且点单张那个弹出来的是「拒绝变更 + 拒绝原因」，语义也不对）。 -->
      {#if item.status === 'pending' && !invalid}
        <span class="actions">
          <button class="btn btn-primary btn-sm" type="button" disabled={actingId === item.id} onclick={() => approve(item)}>
            {actingId === item.id ? '处理中…' : '批准生效'}
          </button>
          <button class="btn btn-secondary btn-sm" type="button" disabled={actingId === item.id} onclick={() => openReject(item)}>
            拒绝
          </button>
        </span>
      {/if}
    </footer>
  </article>
{/snippet}

{#if loading}
  <LoadingState label="正在加载审批单…" />
{:else if !items.length}
  <EmptyState title={filter === 'pending' ? '没有待审批的变更' : '暂无审批单'} icon="clipboard" />
{:else}
  <section class="list">
    {#each groups as group (group.task_id)}
      <section class="group">
        <header class="group-head">
          <a class="task-link" href="/tasks/{group.task_key}">
            <code class="mono">{group.task_key}</code> {group.task_title}
          </a>
          {#if group.live.length}<span class="badge st-pending">{group.live.length} 待审批</span>{/if}
          {#if group.invalid.length}<span class="badge st-stale">{group.invalid.length} 失效</span>{/if}
        </header>

        {#each group.live as item (item.id)}
          {@render card(item)}
        {/each}

        {#if group.invalid.length}
          <!-- 失效单只有这一个出口：展开看是哪几张，或者一次清掉（2026-10-26 收口） -->
          <div class="invalid-bar">
            <span>这些单批准会失败，清掉只是把队列收拾干净</span>
            <span class="invalid-actions">
              <button class="link-btn" type="button" onclick={() => toggleInvalid(group.task_id)}>
                {expandedInvalid[group.task_id] ? '收起' : '展开'}
              </button>
              <button class="link-btn danger" type="button" onclick={() => (cleanupTarget = group)}>全部标记失效</button>
            </span>
          </div>
          {#if expandedInvalid[group.task_id]}
            {#each group.invalid as item (item.id)}
              {@render card(item)}
            {/each}
          {/if}
        {/if}

        {#each group.resolved as item (item.id)}
          {@render card(item)}
        {/each}
      </section>
    {/each}
  </section>
{/if}

<!-- 拒绝弹窗 -->
<Modal open={!!rejectTarget} title="拒绝变更" width={460} onClose={() => (rejectTarget = null)}>
  {#if rejectTarget}
    <p class="reject-desc">
      确定拒绝 <code class="mono">{rejectTarget.task_key}</code> 的变更（{rejectTarget.risk_fields.join('、')}）吗？变更不会落库。
    </p>
    <label class="note-field">
      <span>拒绝原因（可选，会通知发起人）</span>
      <textarea class="field" bind:value={rejectNote} rows="3" maxlength="500" placeholder="例如：排期已和客服对齐，暂不改负责人"></textarea>
    </label>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (rejectTarget = null)}>取消</button>
    <button class="btn btn-secondary danger" type="button" onclick={confirmReject} disabled={rejecting}>
      {rejecting ? '拒绝中…' : '确认拒绝'}
    </button>
  {/snippet}
</Modal>

<!-- 批量清理失效单 -->
<Modal open={!!cleanupTarget} title="清理失效审批单" width={460} onClose={() => (cleanupTarget = null)}>
  {#if cleanupTarget}
    <p class="reject-desc">
      <code class="mono">{cleanupTarget.task_key}</code> 上这 {cleanupTarget.invalid.length} 张单的基线已失效，
      批准只会报错。清理会将它们标记为「已拒绝」并通知发起人，任务不变。
    </p>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (cleanupTarget = null)}>取消</button>
    <button class="btn btn-secondary danger" type="button" onclick={confirmCleanup} disabled={cleaning}>
      {cleaning ? '清理中…' : '确认清理'}
    </button>
  {/snippet}
</Modal>

<style>
  /* .segmented 已统一在 components.css；过滤器渲染在页头（父页面），这里只剩列表 */
  .list { display: grid; gap: 16px; }
  .group { display: grid; gap: 8px; }
  .group-head { display: flex; align-items: center; gap: 8px; padding: 0 2px; }
  .task-link { flex: 1; min-width: 0; color: var(--color-text); text-decoration: none; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .task-link:hover { color: var(--color-primary-strong); }
  .mono { font-family: var(--font-mono); font-size: 12px; color: var(--color-primary-strong); }
  .badge { flex: none; display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 12px; font-weight: 500; }
  .st-pending { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .st-approved { background: color-mix(in srgb, var(--color-success) 15%, transparent); color: var(--color-success); }
  .st-rejected { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .st-expired { background: var(--color-surface-sunken); color: var(--color-text-muted); }
  .st-superseded { background: var(--color-surface-sunken); color: var(--color-text-muted); }
  .st-cancelled { background: var(--color-surface-sunken); color: var(--color-text-muted); }
  .st-stale { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .card { display: grid; gap: 8px; background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); padding: 12px 16px; }
  .card.is-invalid { border-style: dashed; }
  .card-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .card-time { font-size: 12px; color: var(--color-text-muted); }
  .stale-note { margin: 0; font-size: 12px; color: var(--color-danger); }
  .diff-list { list-style: none; margin: 0; padding: 10px 12px; display: grid; gap: 6px; background: var(--color-surface-sunken); border-radius: var(--radius-md); font-size: 13px; }
  .diff-list li { display: flex; gap: 8px; align-items: baseline; }
  .diff-label { flex: none; color: var(--color-text-muted); }
  .diff-value { min-width: 0; }
  .card-foot { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .meta { flex: 1; min-width: 240px; font-size: 12px; color: var(--color-text-muted); }
  .actions { display: flex; gap: 8px; }
  /* 底栏操作再收一档：全局 btn-sm 是 32px（紧凑档），但卡片底栏里跟 12px 的 meta 文字并排仍显厚重，
     降到 28px、横向 padding 收到 9px —— 与徽标、页头 segmented 的密度一致 */
  .actions .btn-sm { min-height: 28px; padding: 3px 9px; }
  .invalid-bar { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 6px 12px; border-radius: var(--radius-md); background: var(--color-surface-sunken); font-size: 12px; color: var(--color-text-muted); }
  .invalid-actions { display: flex; gap: 12px; flex: none; }
  .link-btn { border: 0; background: none; padding: 0; font-size: 12px; color: var(--color-primary-strong); cursor: pointer; }
  .link-btn:hover { text-decoration: underline; }
  .link-btn.danger { color: var(--color-danger); }
  .reject-desc { margin: 0 0 12px; font-size: 13px; }
  .note-field { display: grid; gap: 6px; }
  .note-field > span { color: var(--color-text-secondary); font-weight: 500; font-size: 13px; }
  .note-field textarea { resize: vertical; }
</style>
