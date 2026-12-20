<script lang="ts">
  import { browser } from '$app/environment';
  import { page } from '$app/state';
  import { onDestroy } from 'svelte';
  import ListView from './ListView.svelte';
  import BoardView from './BoardView.svelte';
  import TimelineView from './TimelineView.svelte';
  import CalendarView from './CalendarView.svelte';
  import GuideTip from '$lib/components/GuideTip.svelte';
  import { chainGuide } from '$lib/features/task-create/chain-guide.svelte';

  // 列表/看板/时间线/日历是同一项目任务的四种视图,合并为「任务」一级 tab;这里持有视图状态与用户偏好。
  type ViewMode = 'list' | 'board' | 'timeline' | 'calendar';
  const VIEW_PREF_KEY = 'projecty.task-view';
  const isViewMode = (value: string | null): value is ViewMode =>
    value === 'list' || value === 'board' || value === 'timeline' || value === 'calendar';

  const projectKey = $derived(String(page.params.projectKey ?? ''));

  // 优先级:URL ?view= > 本地偏好 > 列表。
  const urlView = page.url.searchParams.get('view');
  const storedView = browser ? localStorage.getItem(VIEW_PREF_KEY) : null;
  let view = $state<ViewMode>(isViewMode(urlView) ? urlView : isViewMode(storedView) ? storedView : 'list');

  // 地址栏变化(重定向进入/前进后退)时同步视图。
  $effect(() => {
    const fromUrl = page.url.searchParams.get('view');
    if (isViewMode(fromUrl)) view = fromUrl;
  });

  function switchView(next: ViewMode) {
    if (next === view) return;
    view = next;
    if (browser) localStorage.setItem(VIEW_PREF_KEY, next);
    // 静默写地址栏(保留 period_id 等既有参数):不经 SvelteKit 导航,
    // 否则 page.url.search 变化会连锁触发视图组件 bindReload 的重复加载。
    const search = new URLSearchParams(page.url.searchParams);
    search.set('view', next);
    history.replaceState(null, '', `?${search.toString()}`);
  }

  // —— 阶段链新手引导（建项目后 CreateProjectModal 跳 ?guide=chain 进来）——
  // 检测到参数就开引导气泡，并静默抹掉参数（保留 view 等既有参数）——刷新/后退不重复触发。
  $effect(() => {
    if (page.url.searchParams.get('guide') !== 'chain') return;
    chainGuide.start();
    const search = new URLSearchParams(page.url.searchParams);
    search.delete('guide');
    const query = search.toString();
    history.replaceState(null, '', query ? `?${query}` : page.url.pathname);
  });
  // 离开任务页即视为放弃引导：active/launching 是模块级状态，不清掉会在下次进来时诈尸。
  onDestroy(() => chainGuide.dismiss());
</script>

{#snippet viewSwitch()}
  <div class="segmented" role="tablist" aria-label="任务视图切换">
    <button type="button" role="tab" class:active={view === 'list'} aria-selected={view === 'list'} onclick={() => switchView('list')}>列表</button>
    <button type="button" role="tab" class:active={view === 'board'} aria-selected={view === 'board'} onclick={() => switchView('board')}>看板</button>
    <button type="button" role="tab" class:active={view === 'timeline'} aria-selected={view === 'timeline'} onclick={() => switchView('timeline')}>时间线</button>
    <button type="button" role="tab" class:active={view === 'calendar'} aria-selected={view === 'calendar'} onclick={() => switchView('calendar')}>日历</button>
  </div>
{/snippet}

{#if view === 'list'}
  <ListView {projectKey} {viewSwitch} />
{:else if view === 'board'}
	<BoardView {projectKey} {viewSwitch} initialLabelId={page.url.searchParams.get('label') ?? undefined} />
{:else if view === 'timeline'}
	<TimelineView {projectKey} {viewSwitch} />
{:else}
	<CalendarView {projectKey} {viewSwitch} />
{/if}

<GuideTip
  open={chainGuide.active}
  title="试试阶段链"
  description="需求 → 方案 → 研发 → 测试，一次生成、自动排好依赖。"
  actionLabel="开始"
  icon="link"
  onAction={() => chainGuide.launch()}
  onClose={() => chainGuide.dismiss()}
/>
