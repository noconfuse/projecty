<script lang="ts">
  import { page } from '$app/state';
  import Tour, { type TourStep } from '$lib/components/Tour.svelte';
  import { updateOnboarding } from '$lib/api/auth';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { listProjectMembers } from '$lib/api/projects';
  import type { ProjectMember } from '$lib/api/types';

  let { children } = $props();

  // 链接必须用绝对路径:相对 href 会按当前 URL 解析,
  // /projects/KEY + ./board 会被解析成 /projects/board(KEY 段被当作文件名丢掉)。
  const projectKey = $derived(decodeURIComponent(page.params.projectKey ?? ''));
  const projectHref = $derived(`/projects/${encodeURIComponent(projectKey)}`);

  // 效能页含逐人「成员负载 / 逾期」数据,只对项目负责人 / 超管开放,与后端
  // `stats::project_efficiency` 的 manager 门禁同口径。成员列表到齐前先不渲染入口,
  // 避免给无权用户闪出 tab;后端仍是最终裁决(URL 直访会拿到 403)。
  let members = $state<ProjectMember[]>([]);
  const canSeeEfficiency = $derived.by(() => {
    if (meStore.isAdmin) return true;
    const meId = meStore.current?.id;
    if (!meId) return false;
    return members.some((m) => m.user_id === meId && m.role === 'manager' && !m.revoked_at);
  });
  $effect(() => {
    const key = projectKey;
    if (!key) return;
    let cancelled = false;
    void listProjectMembers(key)
      .then((res) => { if (!cancelled) members = res.data.items; })
      .catch(() => { if (!cancelled) members = []; });
    return () => { cancelled = true; };
  });
  // 看板/列表/子任务/时间线/日历同属「项目任务」实体,收进任务页(tab=任务;四者为页内视图切换)。
  // 成员=项目级配置独立成 tab;设置收敛项目级偏好。
  const tabs = $derived([
    { label: '概览', href: projectHref },
    { label: '任务', href: `${projectHref}/tasks` },
    { label: '文档', href: `${projectHref}/wiki` },
    { label: '工时', href: `${projectHref}/work-logs` },
    ...(canSeeEfficiency ? [{ label: '效能', href: `${projectHref}/efficiency` }] : []),
    { label: '里程碑', href: `${projectHref}/milestones` },
    { label: '周期', href: `${projectHref}/periods` },
    { label: '成员', href: `${projectHref}/members` },
    { label: '日志', href: `${projectHref}/logs` },
    { label: '设置', href: `${projectHref}/settings` },
  ]);

  const pathname = $derived(page.url.pathname.replace(/\/+$/, ''));
  const isActive = (href: string) => pathname === href.replace(/\/+$/, '');

  // 首次进入项目的 tab 导览(每用户一次,进度存 onboarding_state.tours.project)。
  // 成员首登录导览未完成时不播,避免两层遮罩叠加。
  const tourSteps: TourStep[] = [
    { selector: '.project-tabs a[href$="/tasks"]', title: '任务', body: '看板 / 列表 / 时间线都在这里，拖拽卡片即可推进状态。', placement: 'bottom' },
    { selector: '.project-tabs a[href$="/wiki"]', title: '文档', body: '项目知识库：需求、设计、会议纪要随项目沉淀。', placement: 'bottom' },
    { selector: '.project-tabs a[href$="/milestones"]', title: '里程碑', body: '标记关键节点，按任务完成度追踪进度。', placement: 'bottom' },
    { selector: '.project-tabs a[href$="/periods"]', title: '周期', body: '把任务划入迭代周期，未完成可一键顺延到下期。', placement: 'bottom' },
    { selector: '.project-tabs a[href$="/settings"]', title: '设置', body: '自定义看板列和状态流转规则，让流程贴合团队。', placement: 'bottom' },
  ];
  let tourClosed = $state(false);
  const toursState = $derived(((meStore.current?.onboarding_state ?? {}).tours ?? {}) as Record<string, unknown>);
  const memberTourPending = $derived(Boolean(meStore.current) && !meStore.isAdmin && meStore.current?.onboarded_at == null);
  const tourVisible = $derived(Boolean(meStore.current) && !memberTourPending && !toursState.project && !tourClosed);

  async function finishTour() {
    tourClosed = true;
    try {
      meStore.set((await updateOnboarding({ tours: { ...toursState, project: true } })).data);
    } catch { /* 写入失败则下次进入重播,不阻塞 */ }
  }
</script>

<div class="project-layout">
  <nav class="project-tabs" aria-label="项目导航">
    {#each tabs as tab}
      <a href={tab.href} class:active={isActive(tab.href)} aria-current={isActive(tab.href) ? 'page' : undefined}>{tab.label}</a>
    {/each}
  </nav>
  {@render children()}
  <Tour steps={tourSteps} visible={tourVisible} onFinish={() => void finishTour()} />
</div>

<style>
  .project-layout { display: grid; gap: 0; }
  .project-tabs { display: flex; flex-wrap: nowrap; gap: 2px; margin-bottom: 16px; overflow-x: auto; overflow-y: hidden; border-bottom: 1px solid var(--color-border); scrollbar-width: thin; }
  .project-tabs a { flex: 0 0 auto; padding: 8px 10px; margin-bottom: -1px; border-bottom: 2px solid transparent; color: var(--color-text-muted); font-size: 13px; transition: color var(--transition-fast), border-color var(--transition-fast); white-space: nowrap; }
  .project-tabs a:hover { color: var(--color-text); }
  .project-tabs a.active { color: var(--color-text); border-bottom-color: var(--color-primary); }
</style>
