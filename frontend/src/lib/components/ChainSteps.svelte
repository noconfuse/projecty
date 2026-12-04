<script lang="ts">
  import type { LabelView, ProjectDependencyEdge, ProjectStatus, TaskView } from '$lib/api/types';
  import ChainGraph from './ChainGraph.svelte';
  import Icon from './icons/Icon.svelte';
  import { orderChainTasks } from '$lib/features/chain-topology';

  // 阶段链面板:任务详情页标题上方展示链的真实拓扑(树图)。
  // 链不是实体(实例化后只剩任务 + 「链:前缀」标签),这里把同标签任务重组出链视图。
  // 树图按链内依赖边拓扑分层:并行分支同层纵排,线性链自然横排 —— 不再需要线性步骤条,
  // 因为那会把同层分支误表示成先后关系,而树图本身就是全貌。
  // 某环被删会在图上自然缺席(顺带暴露断链)。
  type Props = {
    projectKey: string;
    currentTaskKey: string;
    /** 「链:前缀」标签(详情页从 task.labels 里找,找不到不渲染本组件)。 */
    chainLabel: LabelView;
    /** 全项目任务(详情页为父任务选择器已加载,这里只筛不发请求)。 */
    tasks: TaskView[];
    /** 全项目依赖边(详情页已加载),只取两端都在链内的边做分层。 */
    edges: ProjectDependencyEdge[];
    statuses: ProjectStatus[];
  };
  let { projectKey, currentTaskKey, chainLabel, tasks, edges, statuses }: Props = $props();

  const chainTasks = $derived(
    orderChainTasks(tasks.filter((t) => t.labels.some((l) => l.id === chainLabel.id)), edges)
  );
  const isDone = (t: TaskView) => statuses.find((s) => s.id === t.status_id)?.category === 'done';
  // chip 上只显示需求名:「链:支付重构」→「支付重构」。
  const chainName = $derived(chainLabel.name.replace(/^链:/, ''));
  const doneCount = $derived(chainTasks.filter(isDone).length);
  // 树图默认收起(并行分支多时很高,常驻会挤占详情页首屏);点头部展开,展开后限高滚动。
  let expanded = $state(false);
</script>

{#if chainTasks.length > 0}
  <div class="chain-panel" aria-label={`阶段链 ${chainName}`}>
    <div class="chain-head">
      <button class="chain-toggle" type="button" aria-expanded={expanded} aria-label={expanded ? '收起阶段链' : '展开阶段链'} onclick={() => (expanded = !expanded)}>
        <span class="chevron" class:open={expanded} aria-hidden="true"><Icon name="chevron-right" size={14} /></span>
        <span class="chain-badge"><Icon name="link" size={13} /> {chainName}</span>
        <span class="chain-progress">{doneCount}/{chainTasks.length} 已完成</span>
      </button>
      <a class="view-all" href="/projects/{projectKey}/tasks?view=board&label={chainLabel.id}" title={`阶段链 ${chainName}（${doneCount}/${chainTasks.length} 已完成）`}>查看全链 →</a>
    </div>
    {#if expanded}
      <div class="tree">
        <ChainGraph members={chainTasks} {edges} {statuses} {currentTaskKey} />
      </div>
    {/if}
  </div>
{/if}

<style>
  .chain-panel {
    margin: 0 0 10px;
    padding: 10px 12px;
    border: 1px solid color-mix(in srgb, var(--color-primary, #2563eb) 22%, transparent);
    border-radius: 10px;
    background: color-mix(in srgb, var(--color-primary, #2563eb) 5%, transparent);
    font-size: 12px;
  }
  .chain-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  /* 折叠开关占满头部左侧:链名/进度/chevron 整块可点。 */
  .chain-toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    padding: 0;
    border: none;
    background: none;
    font: inherit;
    cursor: pointer;
    text-align: left;
  }
  .chevron {
    flex-shrink: 0;
    /* 面板正文 12px,箭头略放大一档更好点。 */
    font-size: 15px;
    line-height: 1;
    color: var(--color-text-muted, #94a3b8);
    transition: transform 0.15s ease;
  }
  .chevron.open { transform: rotate(90deg); }
  .chain-badge {
    flex-shrink: 0;
    font-weight: 600;
    color: var(--color-primary, #2563eb);
    white-space: nowrap;
  }
  .chain-progress {
    flex-shrink: 0;
    color: var(--color-text-muted, #94a3b8);
  }
  .view-all {
    margin-left: auto;
    flex-shrink: 0;
    color: var(--color-primary, #2563eb);
    text-decoration: none;
    white-space: nowrap;
  }
  .view-all:hover { text-decoration: underline; }
  /* 展开后限高:并行分支多、层级深时树图会很高,超出部分内部滚动。 */
  .tree {
    margin-top: 8px;
    max-height: 320px;
    overflow: auto;
    padding: 2px;
  }
</style>
