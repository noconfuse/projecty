<script lang="ts">
  import { page } from '$app/state';
  import { onMount } from 'svelte';
  import { isVersionConflict } from '$lib/api/client';
  import { listMilestones, createMilestone, updateMilestone, deleteMilestone } from '$lib/api/milestones';
  import { listProjectMembers } from '$lib/api/projects';
  import { activeMembers } from '$lib/features/task-permissions';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import type { Milestone, ProjectMember } from '$lib/api/types';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import DatePicker from '$lib/components/DatePicker.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';

  const projectKey = $derived(String(page.params.projectKey ?? ''));
  let milestones = $state<Milestone[]>([]);
  let members = $state<ProjectMember[]>([]);
  let loading = $state(true);

  // 权限:当前用户是否为该项目 manager 或超管。
  // ⚠️ 与 `settings/+page.svelte` 的 `canEdit`、`members/+page.svelte` 的 `canManage` **同一套房规**。
  //    后端本模块的**全部写操作都是 `require_manager`**
  //    (`milestones/service.rs` 的 create / update / delete;读的 list 只要项目可见)。
  //    而本页此前**一处门禁都没有** ⇒ 只能看项目的人也会看到「＋新建 / 编辑 / 删除」,
  //    **点一次 403 一次**(界面承诺了后端不认的事)。
  const canManage = $derived.by(() => {
    if (meStore.isAdmin) return true;
    const meId = meStore.current?.id;
    if (!meId) return false;
    return members.some((m) => m.user_id === meId && m.role === 'manager' && !m.revoked_at);
  });

  // 表单状态 (新建 + 编辑共用)
  let formOpen = $state(false);
  let editingId = $state<string | null>(null);
  let formName = $state('');
  let formDueDate = $state('');
  let formOwnerId = $state<string | null>(null);
  let formSaving = $state(false);

  // computed_status → 显示映射
  const STATUS_LABEL: Record<string, string> = {
    reached: '已达成',
    no_tasks: '待关联任务',
    on_track: '正常',
    at_risk: '有风险',
    delayed: '已延误',
    no_due_date: '无截止',
  };
  const STATUS_CLASS: Record<string, string> = {
    reached: 'status-done',
    no_tasks: 'status-none',
    on_track: 'status-ok',
    at_risk: 'status-risk',
    delayed: 'status-delayed',
    no_due_date: 'status-none',
  };

  // 项目成员 → Dropdown 选项
  const ownerOptions = $derived([
    { value: '', label: '默认（项目负责人）' },
    // ⚠️ 用 activeMembers：候选人里不该出现已被移出项目的人（同 MemberPicker）。
    ...activeMembers(members).map((m) => ({ value: m.user_id, label: `${m.display_name}（${m.role}）` })),
  ]);

  const reachedCount = $derived(milestones.filter((m) => m.computed_status === 'reached').length);
  const riskCount = $derived(milestones.filter((m) => m.computed_status === 'at_risk' || m.computed_status === 'delayed').length);

  onMount(load);

  async function load() {
    try {
      const [ms, mb] = await Promise.all([
        listMilestones(projectKey),
        listProjectMembers(projectKey),
      ]);
      milestones = ms.data.items;
      members = mb.data.items;
    } catch (e) {
      toastErr(e, '里程碑加载失败');
    } finally {
      loading = false;
    }
  }

  function openCreate() {
    if (!canManage) return;
    editingId = null;
    formName = '';
    formDueDate = '';
    formOwnerId = null;
    formOpen = true;
  }

  function openEdit(item: Milestone) {
    if (!canManage) return;
    editingId = item.id;
    formName = item.name;
    formDueDate = item.due_date ?? '';
    formOwnerId = item.owner_user_id;
    formOpen = true;
  }

  async function submitForm() {
    if (!canManage) return;
    if (!formName.trim()) {
      toast.error('请输入里程碑名称');
      return;
    }
    formSaving = true;
    try {
      if (editingId) {
        await updateMilestone(editingId, {
          name: formName.trim(),
          due_date: formDueDate || null,
          owner_user_id: formOwnerId,
          // 乐观锁（docs/21）：带上读到的 updated_at。
          expected_updated_at: milestones.find((i) => i.id === editingId)?.updated_at,
        });
      } else {
        await createMilestone(projectKey, {
          name: formName.trim(),
          due_date: formDueDate || null,
          owner_user_id: formOwnerId,
        });
      }
      // 统一重拉：写接口只返回单条视图，列表里还有按任务聚合的进度 / 负责人 fallback。
      // 曾直接用单条响应覆盖列表项 ⇒ progress_percent / task_done 被抹成 0，
      // 要切 tab 重新 list 才恢复。后端已修返回口径，这里仍以列表为唯一真相。
      await load();
      formOpen = false;
    } catch (e) {
      if (isVersionConflict(e)) {
        toast.error('里程碑已被他人修改，已为你刷新最新数据，请重试');
        await load();
      } else {
        toastErr(e, editingId ? '更新里程碑失败' : '创建里程碑失败');
      }
    } finally {
      formSaving = false;
    }
  }

  async function remove(item: Milestone) {
    if (!canManage) return;
    if (!(await confirmDialog({ title: '删除里程碑', message: `确定删除里程碑「${item.name}」吗？`, confirmLabel: '删除', danger: true }))) return;
    try {
      await deleteMilestone(item.id);
      milestones = milestones.filter((i) => i.id !== item.id);
    } catch (e) {
      toastErr(e, '删除里程碑失败');
    }
  }

  function daysToDue(due: string | null): string {
    if (!due) return '';
    const today = new Date(); today.setHours(0, 0, 0, 0);
    const d = new Date(due + 'T00:00:00');
    const delta = Math.round((d.getTime() - today.getTime()) / (1000 * 60 * 60 * 24));
    if (delta < 0) return `逾期 ${-delta} 天`;
    if (delta === 0) return '今天截止';
    if (delta <= 7) return `${delta} 天后截止`;
    return `截止 ${due}`;
  }
</script>

<div class="page-head">
  <div class="meta-row">
    <span class="meta-item">共 {milestones.length} 个里程碑</span>
    {#if reachedCount > 0}<span class="sep">·</span><span class="meta-item ok">{reachedCount} 已达成</span>{/if}
    {#if riskCount > 0}<span class="sep">·</span><span class="meta-item danger">{riskCount} 有风险</span>{/if}
  </div>
  <div class="header-actions">
    {#if canManage}
      <button class="btn btn-primary btn-sm" onclick={openCreate}>＋ 新建里程碑</button>
    {/if}
  </div>
</div>

{#if loading}
  <LoadingState label="正在加载里程碑…" />
{:else}
  <section class="milestone-grid">
    {#each milestones as item}
      <div class="milestone-card" class:reached={item.computed_status === 'reached'}>
        <div class="card-head">
          <div class="status-pill {STATUS_CLASS[item.computed_status] ?? 'status-none'}">
            {STATUS_LABEL[item.computed_status] ?? item.computed_status}
          </div>
          {#if canManage}
            <button class="text-btn" onclick={() => openEdit(item)} title="编辑">编辑</button>
          {/if}
        </div>

        <!-- 非 manager 时这块只是信息卡片(role/tabindex 一并摘掉) ⇒ 触发 a11y_no_noninteractive_tabindex。
             linter 看不出这两个三元是联动的,属误报,故豁免。 -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="card-body"
          role={canManage ? 'button' : undefined}
          tabindex={canManage ? 0 : undefined}
          onclick={() => openEdit(item)}
        >
          <strong class="name">{item.name}</strong>

          <div class="meta">
            <span class="owner" title={item.owner_name ?? '项目负责人（默认）'}>
              <span class="avatar">{(item.owner_name ?? '项目').charAt(0)}</span>
              {item.owner_name ?? '项目负责人'}
            </span>
            {#if item.due_date}
              <span class="due" class:overdue={item.computed_status === 'delayed'}>{daysToDue(item.due_date)}</span>
            {:else}
              <span class="due muted">未设截止</span>
            {/if}
          </div>

          <div class="progress">
            <div class="bar">
              <div class="fill {STATUS_CLASS[item.computed_status] ?? ''}" style="width: {item.progress_percent}%"></div>
            </div>
            <span class="pct">{item.progress_percent}%</span>
          </div>

          <div class="task-count">
            {item.task_total > 0 ? `任务 ${item.task_done}/${item.task_total}` : '未关联任务'}
          </div>
        </div>

        {#if canManage}
          <div class="card-actions">
            <span class="auto-tag">自动判定</span>
            <button class="action-btn danger" onclick={() => remove(item)} title="删除里程碑" aria-label={`删除里程碑「${item.name}」`}>
              <Icon name="trash" size={14} /> 删除
            </button>
          </div>
        {/if}
      </div>
    {:else}
      <EmptyState title="还没有里程碑" size="sm" />
    {/each}
  </section>
{/if}

<Modal open={formOpen} title={editingId ? '编辑里程碑' : '新建里程碑'} width={480} onClose={() => (formOpen = false)}>
  <form id="milestone-form" class="form-stack" onsubmit={(e) => { e.preventDefault(); submitForm(); }}>
    <label>
      <span>里程碑名称 <em>*</em></span>
      <input bind:value={formName} placeholder="例如：MVP 发布" />
    </label>
    <label>
      <span>截止日期</span>
      <DatePicker value={formDueDate || null} withTime={false} placeholder="选择日期" class="boxed" onchange={(iso) => (formDueDate = iso ?? '')} />
    </label>
    <label>
      <span>负责人</span>
      <Dropdown value={formOwnerId ?? ''} options={ownerOptions} class="boxed" onselect={(v) => (formOwnerId = v || null)} />
      <small class="hint">不选则默认归项目负责人</small>
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (formOpen = false)}>取消</button>
    <button class="btn btn-primary" type="submit" form="milestone-form" disabled={formSaving}>{formSaving ? '保存中…' : (editingId ? '保存修改' : '创建里程碑')}</button>
  {/snippet}
</Modal>

<style>
  .milestone-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 12px;
  }
  .milestone-card {
    position: relative;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    padding: 14px 14px 12px;
    background: var(--color-surface);
    transition: border-color 0.15s, box-shadow 0.15s;
    display: grid;
    grid-template-rows: auto 1fr auto;
    gap: 8px;
  }
  .milestone-card:hover { border-color: var(--color-border-strong); box-shadow: 0 2px 8px rgba(0,0,0,0.06); }
  .milestone-card.reached { opacity: 0.75; }
  .milestone-card.reached .name { text-decoration: line-through; color: var(--color-text-muted); }

  .card-head {
    display: flex; align-items: center; justify-content: space-between;
  }
  .status-pill {
    font-size: 12px; padding: 2px 8px; border-radius: 999px;
    background: var(--color-bg-muted); color: var(--color-text-muted);
  }
  .status-pill.status-done { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .status-pill.status-ok { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .status-pill.status-risk { background: color-mix(in srgb, var(--color-warning) 14%, transparent); color: var(--color-warning); }
  .status-pill.status-delayed { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); }
  .status-pill.status-none { background: var(--color-hover); color: var(--color-text-muted); }

  .text-btn { background: none; border: none; color: var(--color-text-muted); font-size: 12px; cursor: pointer; padding: 2px 4px; border-radius: 4px; }
  .text-btn:hover { color: var(--color-primary); background: var(--color-bg-muted); }

  .card-body { display: grid; gap: 8px; cursor: pointer; }
  .name { font-size: 15px; font-weight: 600; color: var(--color-text); }

  .meta { display: flex; flex-wrap: wrap; gap: 10px; font-size: 12px; color: var(--color-text-muted); align-items: center; }
  .owner { display: flex; align-items: center; gap: 6px; }
  .avatar {
    width: 20px; height: 20px; border-radius: 50%;
    background: var(--color-primary); color: #fff;
    font-size: 11px; font-weight: 600;
    display: grid; place-items: center;
  }
  .due.overdue { color: var(--color-danger); font-weight: 500; }
  .due.muted { color: var(--color-text-muted); }

  .progress { display: flex; align-items: center; gap: 8px; }
  .bar { flex: 1; height: 6px; background: var(--color-bg-muted); border-radius: 3px; overflow: hidden; }
  .fill { height: 100%; border-radius: 3px; background: var(--color-primary); transition: width 0.3s; }
  .fill.status-done { background: #16a34a; }
  .fill.status-risk { background: #d97706; }
  .fill.status-delayed { background: #dc2626; }
  .pct { font-size: 12px; color: var(--color-text-muted); min-width: 32px; text-align: right; }

  .task-count { font-size: 12px; color: var(--color-text-muted); }

  /* 底栏：左侧是只读口径标签，右侧只留删除 —— 达成不再是可点动作，
     也就不会再和 × 挤在一起被误点。 */
  .card-actions {
    display: flex; align-items: center; gap: 8px;
    justify-content: space-between;
    padding-top: 8px; border-top: 1px solid var(--color-border);
  }
  .auto-tag { font-size: 11px; color: var(--color-text-muted); }
  .action-btn {
    display: inline-flex; align-items: center; gap: 6px;
    min-height: 32px; padding: 5px 10px;
    border: 1px solid var(--color-border); border-radius: 6px;
    background: none; color: var(--color-text-secondary);
    font-family: inherit; font-size: 12px; font-weight: 500;
    cursor: pointer; white-space: nowrap;
  }
  .action-btn:hover { background: var(--color-bg-muted); color: var(--color-primary); border-color: var(--color-border-strong); }
  .action-btn:focus-visible { outline: 2px solid var(--color-primary); outline-offset: 2px; }
  .action-btn.danger { margin-left: auto; color: var(--color-text-muted); }
  .action-btn.danger:hover {
    color: var(--color-danger); border-color: var(--color-danger);
    background: color-mix(in srgb, var(--color-danger) 8%, transparent);
  }

  .form-stack label { font-size: 13px; display: grid; gap: 4px; }
  .form-stack label > span { color: var(--color-text-secondary); font-weight: 500; }
  .form-stack em { color: var(--color-danger); font-style: normal; }
  .hint { color: var(--color-text-muted); font-size: 12px; }
</style>
