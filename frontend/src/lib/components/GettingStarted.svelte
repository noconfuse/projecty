<script lang="ts">
  // 管理员开局清单 2.0:仅超管可见,数据驱动打勾,进度存服务端(onboarding_state.checklist)。
  // 五步走:组织架构 → 添加成员 → 创建项目 → 配置工作流 → agent 接手;
  // 步骤 1/3 提供「让 agent 代劳」次级入口(API Key + 可复制提示词)。
  // 右下角悬浮卡片;全部完成或手动关闭后消失;可最小化为小胶囊避免遮挡。
  import { onMount } from 'svelte';
  import { listUsers } from '$lib/api/users';
  import { listDepartments } from '$lib/api/departments';
  import { listMyApiKeys } from '$lib/api/api_keys';
  import { listStatuses } from '$lib/api/projects';
  import { listProjectRules } from '$lib/api/transition-rules';
  import { updateOnboarding } from '$lib/api/auth';
  import type { ProjectStatus, ProjectView } from '$lib/api/types';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import Icon from './icons/Icon.svelte';

  let { projectCount, firstProject }: { projectCount: number; firstProject: ProjectView | null } = $props();

  // 项目默认工作流(未自定义过时与后端初始化一致)
  const DEFAULT_WORKFLOW: [string, string][] = [['待处理', 'todo'], ['进行中', 'active'], ['评审中', 'review'], ['已完成', 'done']];

  const ORG_PROMPT = `请帮我在朴捷项目管理系统中初始化组织架构（部门树）：
1. 先调用 list_departments 查看现有部门；
2. 按我给的部门结构逐层创建（先顶级后子级）：create_department(name, code, parent_id?)；
3. 如有需要，用 update_department 调整名称/排序，delete_department 删除建错的部门；
4. 完成后把创建好的部门层级整理成清单给我。
（成员账号我会自己在「用户」页创建，你不用建。）
我的部门结构如下：`;

  const PROJECT_PROMPT = `请帮我在朴捷项目管理系统中创建一个项目：
1. 调用 create_project(project_key, name, description?)，project_key 用 2-6 位大写字母缩写；
2. 创建后把 project_key 告诉我，我会到项目「设置」里配置看板列和流转规则。
项目需求如下：`;

  type ChecklistState = { dismissed?: boolean; folded?: boolean };

  let deptCount = $state(0);
  let memberCount = $state(0);
  let apiKeyCount = $state(0);
  let workflowDone = $state(false);
  let loaded = $state(false);
  let agentOpen = $state<string | null>(null);

  // 引导状态直接从 meStore 派生(服务端持久化,换设备不重播)
  const checklistState = $derived(((meStore.current?.onboarding_state ?? {}).checklist ?? {}) as ChecklistState);
  const dismissed = $derived(Boolean(checklistState.dismissed));
  const folded = $derived(Boolean(checklistState.folded));

  const hasOrg = $derived(deptCount >= 1);
  const hasMembers = $derived(memberCount > 1);
  const hasProject = $derived(projectCount > 0);
  const hasAgent = $derived(apiKeyCount > 0);
  const doneCount = $derived(Number(hasOrg) + Number(hasMembers) + Number(hasProject) + Number(workflowDone) + Number(hasAgent));
  const visible = $derived(loaded && meStore.isAdmin && !dismissed && doneCount < 5);

  function isDefaultWorkflow(statuses: ProjectStatus[]) {
    return statuses.length === DEFAULT_WORKFLOW.length
      && DEFAULT_WORKFLOW.every(([name, category], i) => statuses[i]?.name === name && statuses[i]?.category === category);
  }

  async function patchChecklist(patch: ChecklistState) {
    const next = { ...checklistState, ...patch };
    // 乐观更新,失败也不阻塞交互
    if (meStore.current) {
      meStore.set({ ...meStore.current, onboarding_state: { ...meStore.current.onboarding_state, checklist: next } });
    }
    try { meStore.set((await updateOnboarding({ checklist: next })).data); } catch { /* 离线时保留本地状态 */ }
  }

  function dismiss() { void patchChecklist({ dismissed: true }); }
  function toggleFold() { void patchChecklist({ folded: !folded }); }

  function go(path: string) { window.location.href = path; }
  function openCreateProject() { window.dispatchEvent(new CustomEvent('create-project:open')); }
  function toggleAgent(key: string) { agentOpen = agentOpen === key ? null : key; }

  let copiedPrompt = $state<string | null>(null);
  let promptCopyTimer: ReturnType<typeof setTimeout> | undefined;
  async function copyPrompt(which: 'org' | 'project') {
    const ok = await copyText(which === 'org' ? ORG_PROMPT : PROJECT_PROMPT);
    copiedPrompt = ok ? which : `!${which}`;
    clearTimeout(promptCopyTimer);
    promptCopyTimer = setTimeout(() => (copiedPrompt = null), 1600);
  }
  const promptIcon = (which: string) =>
    copiedPrompt === which ? 'check' : copiedPrompt === `!${which}` ? 'alert' : 'copy';
  const promptTitle = (which: string) =>
    copiedPrompt === which ? '已复制提示词' : copiedPrompt === `!${which}` ? '复制失败，请手动选择' : '复制提示词';

  // 首个项目就绪后拉取其工作流配置,判定第 4 步
  $effect(() => {
    const p = firstProject;
    if (!p || !meStore.isAdmin) { workflowDone = false; return; }
    void (async () => {
      try {
        const [statuses, rules] = await Promise.all([listStatuses(p.project_key), listProjectRules(p.id)]);
        workflowDone = !isDefaultWorkflow(statuses.data) || rules.data.length > 0;
      } catch { /* 拉取失败按未完成处理 */ }
    })();
  });

  onMount(async () => {
    if (!meStore.isAdmin) { loaded = true; return; }
    const [depts, users, keys] = await Promise.allSettled([
      listDepartments(),
      listUsers({ page: 1, page_size: 2 }),
      listMyApiKeys(),
    ]);
    if (depts.status === 'fulfilled') deptCount = depts.value.data.items.filter((d) => !d.deleted_at).length;
    if (users.status === 'fulfilled') memberCount = users.value.data.has_more ? 2 : users.value.data.items.length;
    if (keys.status === 'fulfilled') apiKeyCount = keys.value.data.filter((k) => !k.revoked_at).length;
    loaded = true;
  });
</script>

{#snippet agentPanel(which: 'org' | 'project')}
  <div class="gs-agent-panel">
    <p>创建一个 API Key 配给你的 agent，再把提示词粘给它，本步即可自动完成。</p>
    <div class="agent-actions">
      <a class="agent-btn" href="/settings/api-keys">创建 API Key</a>
      <button class="agent-btn" type="button" onclick={() => void copyPrompt(which)} title={promptTitle(which)} aria-label="复制提示词">
        <Icon name={promptIcon(which)} size={14} />
      </button>
    </div>
  </div>
{/snippet}

{#if visible}
  {#if folded}
    <button class="gs-pill" type="button" onclick={toggleFold} aria-label="展开开始搭建清单">
      <span class="pill-ring" style="--p:{doneCount / 5}"></span>
      开始搭建 {doneCount}/5
    </button>
  {:else}
    <aside class="getting-started" aria-label="开始搭建">
      <div class="gs-head">
        <strong>开始搭建朴捷</strong>
        <span class="gs-progress">{doneCount}/5</span>
        <span class="spacer"></span>
        <button class="gs-icon" type="button" aria-label="最小化" title="最小化" onclick={toggleFold}>—</button>
        <button class="gs-icon" type="button" aria-label="不再显示" title="不再显示" onclick={dismiss}><Icon name="x" size={14} /></button>
      </div>
      <ul class="gs-list">
        <li>
          <button class="gs-step" class:done={hasOrg} type="button" onclick={() => go('/departments')}>
            <span class="check">{#if hasOrg}<Icon name="check" size={13} />{/if}</span>
            <span class="item-body">
              <strong>搭建组织架构</strong>
              <span class="item-hint">先建部门，成员和项目都挂在部门下</span>
            </span>
            <span class="arrow" aria-hidden="true">›</span>
          </button>
          {#if !hasOrg}
            <button class="gs-agent-link" type="button" onclick={() => toggleAgent('org')}><Icon name="bot" size={14} /> 让 agent 代劳 {agentOpen === 'org' ? '▴' : '▾'}</button>
            {#if agentOpen === 'org'}{@render agentPanel('org')}{/if}
          {/if}
        </li>
        <li>
          <button class="gs-step" class:done={hasMembers} type="button" onclick={() => go('/departments')}>
            <span class="check">{#if hasMembers}<Icon name="check" size={13} />{/if}</span>
            <span class="item-body">
              <strong>邀请团队成员</strong>
              <span class="item-hint">生成邀请链接发给同事，点开即可自助注册</span>
            </span>
            <span class="arrow" aria-hidden="true">›</span>
          </button>
        </li>
        <li>
          <button class="gs-step" class:done={hasProject} type="button" onclick={openCreateProject}>
            <span class="check">{#if hasProject}<Icon name="check" size={13} />{/if}</span>
            <span class="item-body">
              <strong>创建第一个项目</strong>
              <span class="item-hint">任务挂在项目下，先建个项目容器</span>
            </span>
            <span class="arrow" aria-hidden="true">›</span>
          </button>
          {#if !hasProject}
            <button class="gs-agent-link" type="button" onclick={() => toggleAgent('project')}><Icon name="bot" size={14} /> 让 agent 代劳 {agentOpen === 'project' ? '▴' : '▾'}</button>
            {#if agentOpen === 'project'}{@render agentPanel('project')}{/if}
          {/if}
        </li>
        <li>
          <button class="gs-step" class:done={workflowDone} type="button" disabled={!hasProject} onclick={() => firstProject && go(`/projects/${firstProject.project_key}/settings`)}>
            <span class="check">{#if workflowDone}<Icon name="check" size={13} />{/if}</span>
            <span class="item-body">
              <strong>配置项目工作流</strong>
              <span class="item-hint">{hasProject ? '自定义看板列和状态流转规则' : '需要先创建一个项目'}</span>
            </span>
            <span class="arrow" aria-hidden="true">›</span>
          </button>
        </li>
        <li>
          <button class="gs-step" class:done={hasAgent} type="button" onclick={() => go('/settings/api-keys')}>
            <span class="check">{#if hasAgent}<Icon name="check" size={13} />{/if}</span>
            <span class="item-body">
              <strong>让 agent 接手协作</strong>
              <span class="item-hint">创建 API Key，把建任务、记工时交给 agent</span>
            </span>
            <span class="arrow" aria-hidden="true">›</span>
          </button>
        </li>
      </ul>
    </aside>
  {/if}
{/if}

<style>
  .getting-started {
    position: fixed; right: 20px; bottom: 20px; z-index: 90;
    width: 320px;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    background: var(--color-surface);
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.14);
    padding: 12px 12px 10px;
    animation: gs-in 0.25s ease-out;
  }
  @keyframes gs-in {
    from { opacity: 0; transform: translateY(10px); }
    to { opacity: 1; transform: translateY(0); }
  }
  .gs-head { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; padding: 0 2px; }
  .gs-head strong { font-size: 13px; }
  .gs-progress { font-size: 12px; color: var(--color-text-muted); }
  .spacer { flex: 1; }
  .gs-icon {
    border: none; background: none; cursor: pointer; padding: 2px 6px;
    color: var(--color-text-muted); font-size: 12px; line-height: 1; border-radius: var(--radius-sm);
  }
  .gs-icon:hover { color: var(--color-text); background: var(--color-surface-hover, rgba(0,0,0,0.04)); }
  .gs-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .gs-step {
    display: flex; align-items: center; gap: 10px; width: 100%;
    padding: 8px 10px; border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: none; cursor: pointer; text-align: left; font: inherit; color: inherit;
    transition: background 0.12s, border-color 0.12s;
  }
  .gs-step:hover:not(:disabled) { background: var(--color-surface-hover, rgba(0,0,0,0.04)); border-color: var(--color-primary, #2563eb); }
  .gs-step:disabled { cursor: not-allowed; opacity: 0.5; }
  .gs-step.done { opacity: 0.65; }
  .gs-step.done .item-body strong { text-decoration: line-through; }
  .check {
    width: 18px; height: 18px; flex: none; border-radius: 50%;
    border: 1.5px solid var(--color-border);
    display: grid; place-items: center;
    font-size: 11px; color: var(--color-primary, #2563eb);
  }
  .gs-step.done .check { border-color: var(--color-primary, #2563eb); }
  .item-body { flex: 1; display: grid; gap: 1px; min-width: 0; }
  .item-body strong { font-size: 13px; font-weight: 500; }
  .item-hint { font-size: 12px; color: var(--color-text-muted); }
  .arrow { flex: none; color: var(--color-text-muted); font-size: 15px; }
  .gs-step:hover:not(:disabled) .arrow { color: var(--color-primary, #2563eb); }
  .gs-agent-link {
    display: block; margin: 4px 0 0 28px; padding: 0;
    border: none; background: none; cursor: pointer;
    font-size: 12px; color: var(--color-primary, #2563eb);
  }
  .gs-agent-link:hover { text-decoration: underline; }
  .gs-agent-panel {
    margin: 6px 0 2px 28px; padding: 8px 10px;
    border: 1px dashed var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface-hover, rgba(0,0,0,0.02));
  }
  .gs-agent-panel p { margin: 0 0 8px; font-size: 12px; color: var(--color-text-muted); line-height: 1.5; }
  .agent-actions { display: flex; gap: 8px; }
  .agent-btn {
    padding: 4px 10px; border: 1px solid var(--color-border); border-radius: var(--radius-sm);
    background: var(--color-surface); color: var(--color-text);
    font-size: 12px; cursor: pointer; text-decoration: none;
  }
  .agent-btn:hover { border-color: var(--color-primary, #2563eb); color: var(--color-primary, #2563eb); }
  .gs-pill {
    position: fixed; right: 20px; bottom: 20px; z-index: 90;
    display: flex; align-items: center; gap: 8px;
    border: 1px solid var(--color-border); border-radius: 999px;
    background: var(--color-surface); color: var(--color-text);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
    padding: 8px 14px; font-size: 12px; cursor: pointer;
    transition: border-color 0.12s;
  }
  .gs-pill:hover { border-color: var(--color-primary, #2563eb); }
  .pill-ring {
    width: 14px; height: 14px; border-radius: 50%; flex: none;
    background: conic-gradient(var(--color-primary, #2563eb) calc(var(--p) * 1turn), var(--color-border) 0);
    -webkit-mask: radial-gradient(farthest-side, transparent calc(100% - 3px), #000 calc(100% - 2.5px));
    mask: radial-gradient(farthest-side, transparent calc(100% - 3px), #000 calc(100% - 2.5px));
  }
</style>
