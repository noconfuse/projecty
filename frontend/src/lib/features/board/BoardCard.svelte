<script lang="ts">
  import Avatar from '$lib/components/Avatar.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import PriorityPill from '$lib/components/PriorityPill.svelte';
  import TaskTypePill from '$lib/components/TaskTypePill.svelte';
  import LabelPill from '$lib/components/LabelPill.svelte';
  import DependencyBadge, { type DependencyRefs } from '$lib/components/DependencyBadge.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import type { TaskView } from '$lib/api/types';

  interface Props {
    task: TaskView;
    /** 父任务 Key,根任务为 null;子任务卡片用它展示归属。 */
    parentKey: string | null;
    /** 依赖 hover 清单索引(task_key → 清单);不传则徽标只有计数无清单。 */
    depRefs?: DependencyRefs;
    dragging: boolean;
    /** 无流转权限的成员禁止拖动卡片(后端仍兜底校验)。 */
    draggable: boolean;
    /** 是否显示删除入口:仅项目管理员(含超管)或任务创建人。 */
    deletable: boolean;
    /** 是否显示复制入口:Member+ 写权限(镜像 domain/permissions.rs 的 require_task_write)。 */
    duplicatable: boolean;
    /** 正在复制/删除的任务 Key:置灰该卡片的 ⋮,防连点。 */
    busyid: string | null;
    ondragstart: (event: DragEvent, task: TaskView) => void;
    ondragend: () => void;
    /** 操作菜单里的「复制」,由看板父级负责调用 API 与刷新。 */
    onduplicate: (task: TaskView) => void;
    /** 操作菜单里的「删除」,确认与 API 调用由看板父级负责。 */
    ondelete: (task: TaskView) => void;
  }

  let { task, parentKey, depRefs, dragging, draggable, deletable, duplicatable, busyid, ondragstart, ondragend, onduplicate, ondelete }: Props = $props();

  // 部分浏览器在拖拽结束后仍会补发一次 click,用标志位吞掉,避免拖完直接跳详情。
  let justDragged = $state(false);

  const isOverdue = $derived(Boolean(task.due_at && new Date(task.due_at) < new Date()));
  const isRoot = $derived(!task.parent_task_id);
  const visibleLabels = $derived(task.labels.slice(0, 3));
  const hiddenLabelCount = $derived(Math.max(0, task.labels.length - 3));
  const blockedByList = $derived(depRefs?.blockedBy.get(task.task_key) ?? []);
  const blocksList = $derived(depRefs?.blocks.get(task.task_key) ?? []);

  function start(event: DragEvent) {
    ondragstart(event, task);
  }

  function end() {
    justDragged = true;
    setTimeout(() => (justDragged = false), 0);
    ondragend();
  }

  function click(event: MouseEvent) {
    if (justDragged) {
      event.preventDefault();
      event.stopPropagation();
      justDragged = false;
      return;
    }
    // 操作区(⋮ 触发按钮 + 弹出面板)是卡片 <a> 的 DOM 后代。菜单项的点击已由它自己的
    // <button> 接管,这里再兜一道:命中操作区就拦下 <a> 的默认激活,免得「点 ⋮ 顺手跳详情」。
    if ((event.target as Element | null)?.closest('.card-actions')) event.preventDefault();
  }

  function pick(action: string) {
    if (action === 'duplicate') onduplicate(task);
    else if (action === 'delete') ondelete(task);
  }
</script>

<a
  class="board-card"
  class:dragging
  class:subtask={!isRoot}
  class:readonly-card={!draggable}
  class:overdue={isOverdue}
  href={`/tasks/${task.task_key}`}
  draggable={draggable}
  data-card-id={task.id}
  ondragstart={start}
  ondragend={end}
  onclick={click}
>
  <span class="card-top">
    <code>{task.task_key}</code>
    <span class="card-pills">
      <TaskTypePill taskType={task.task_type} /><PriorityPill priority={task.priority} />
      {#if duplicatable || deletable}
        <span class="card-actions">
          <ActionMenu
            actions={[
              ...(duplicatable ? [{ value: 'duplicate', label: '复制' }] : []),
              ...(deletable ? [{ value: 'delete', label: '删除', danger: true }] : [])
            ]}
            ariaLabel={`任务 ${task.task_key} 的操作`}
            panelWidth={130}
            disabled={busyid === task.task_key}
            onselect={pick}
          />
        </span>
      {/if}
    </span>
  </span>
  {#if parentKey}<span class="subtask-parent-chip" title="子任务 · 所属父任务">↳ {parentKey}</span>{/if}
  <strong>{task.title}</strong>
  {#if visibleLabels.length}
    <span class="card-labels">
      {#each visibleLabels as label (label.id)}
        <LabelPill name={label.name} />
      {/each}
      {#if hiddenLabelCount}<span class="label-more">+{hiddenLabelCount}</span>{/if}
    </span>
  {/if}
  {#if task.periods.length || task.milestone_name}
    <span class="card-meta-pills">
      {#each task.periods.slice(0, 2) as period (period.id)}
        <span class="meta-pill period-pill" title="所属周期">{period.name}</span>
      {/each}
      {#if task.periods.length > 2}<span class="meta-pill period-pill">+{task.periods.length - 2}</span>{/if}
      {#if task.milestone_name}
        <span class="meta-pill milestone-pill" title="所属里程碑"><Icon name="flag" size={12} /> {task.milestone_name}</span>
      {/if}
    </span>
  {/if}
  <span class="card-bottom">
    <small class:danger={isOverdue}>{task.due_at ? `截止 ${new Date(task.due_at).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })}` : isRoot && task.subtask_total ? '未设置截止时间' : ''}</small>
    <span class="card-bottom-right">
      <DependencyBadge blockedByCount={task.blocked_by_open_count} blocksCount={task.blocks_open_count} {blockedByList} {blocksList} />
      {#if isRoot && task.subtask_total}
        <span class="subtask-progress" title="子任务完成进度">{task.subtask_done}/{task.subtask_total}</span>
      {/if}
      {#if task.assignee_name}
        <span class="assignee"><Avatar name={task.assignee_name} size={18} />{task.assignee_name}</span>
      {/if}
    </span>
  </span>
</a>

<style>
  .board-card {
    display: grid;
    gap: 8px;
    padding: 10px 12px;
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border);
    border-left: 3px solid transparent;
    border-radius: var(--radius-md);
    cursor: grab;
    text-decoration: none;
    color: var(--color-text);
    transition: border-color var(--transition-fast), background-color var(--transition-fast);
  }
  .board-card:hover { border-color: var(--color-border-strong); }
  .board-card.overdue { border-left-color: var(--color-danger); }
  /* 子任务卡往「轻」做,与父任务拉开层级:虚线框 + 无底 + 更紧凑 + 标题小一号 + 中性灰父 Key chip;
     父任务是白底实线卡 + 子任务进度徽标——靠「实/虚、重/轻」对比表达归属,不用颜色抢眼。 */
  .board-card.subtask {
    border: 1px dashed var(--color-border-strong);
    background: transparent;
    padding: 8px 12px;
  }
  .board-card.subtask:hover { background: var(--color-surface-raised); }
  .board-card.subtask.overdue { border-color: var(--color-danger); }
  .board-card.subtask strong { font-size: 13px; font-weight: 400; }
  .board-card:active { cursor: grabbing; }
  .board-card.readonly-card, .board-card.readonly-card:active { cursor: pointer; }
  .board-card.dragging { opacity: 0.4; }
  .card-top { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  .card-pills { display: inline-flex; align-items: center; gap: 4px; }
  /* 卡片操作收进 ⋮ 菜单(与任务详情页、任务列表行同一个 ActionMenu):悬停卡片时显现,
     focus-within 兜住键盘用户。触发按钮 28×28 比原先 13px 的垃圾桶高,用负外边距把它
     收回到原高度,免得整列卡片被一个操作入口撑高。 */
  .card-actions { display: inline-flex; margin: -5px -6px -5px 0; opacity: 0; transition: opacity var(--transition-fast); }
  .board-card:hover .card-actions, .card-actions:focus-within { opacity: 1; }
  .card-top code { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }
  .subtask-parent-chip {
    justify-self: start;
    margin-top: -2px;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--color-hover);
    color: var(--color-text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .board-card strong { font-size: 14px; font-weight: 500; line-height: 1.45; }
  .card-labels { display: flex; flex-wrap: wrap; gap: 4px; }
  .label-more { align-self: center; color: var(--color-text-muted); font-size: 11px; }
  .card-meta-pills { display: flex; flex-wrap: wrap; gap: 4px; }
  .meta-pill { font-size: 11px; padding: 1px 7px; border-radius: 999px; line-height: 1.6; }
  .period-pill { background: color-mix(in srgb, var(--color-primary) 16%, transparent); color: var(--color-primary); }
  .milestone-pill { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .card-bottom { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  .board-card small { color: var(--color-text-muted); font-size: 12px; }
  .board-card small.danger { color: var(--color-danger); font-weight: 500; }
  .card-bottom-right { display: inline-flex; align-items: center; gap: 8px; min-width: 0; }
  .subtask-progress { padding: 1px 6px; border-radius: 999px; background: var(--color-hover); color: var(--color-text-muted); font-family: var(--font-mono); font-size: 11px; }
  .assignee { display: inline-flex; align-items: center; gap: 5px; color: var(--color-text-muted); font-size: 12px; min-width: 0; }
</style>
