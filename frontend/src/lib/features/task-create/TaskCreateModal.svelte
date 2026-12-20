<script lang="ts">
  import { untrack } from 'svelte';
  import Modal from '$lib/components/Modal.svelte';
  import DatePicker from '$lib/components/DatePicker.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import FileComposer from '$lib/components/FileComposer.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listProjectMembers, listStatuses } from '$lib/api/projects';
  import { listPeriods } from '$lib/api/periods';
  import { listMilestones } from '$lib/api/milestones';
  import { createTask } from '$lib/api/tasks';
  import { instantiateTaskChain, listChainTemplates, type ChainTemplate } from '$lib/api/task-chains';
  import { uploadTaskAttachmentResumable, MAX_ATTACHMENT_BYTES } from '$lib/api/attachments';
  import type { Milestone, Period, ProjectMember, ProjectStatus, TaskView } from '$lib/api/types';
  import MemberPicker from '$lib/features/task-list/MemberPicker.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { isFlowExempt } from '$lib/features/task-permissions';
  import { taskTypeOptions } from '$lib/features/task-types';
  import { toast } from '$lib/features/ui/toast.svelte';

  // **全站唯一的新建任务模态**（2026-10-09 从 `routes/(app)/projects/[projectKey]/tasks/`
  // 挪到 `$lib`，好让 wiki 文档页也能复用）。表单状态下拉数据自包含，
  // 宿主只需提供 open/onClose，并在 onCreated 里刷新各自视图。
  // 宿主：BoardView / ListView / TimelineView / CalendarView / wiki 文档页（建完自动关联该文档）。
  // ⚠️ `loaded` 只在**首次打开**时拉一次下拉数据 ⇒ 换项目时宿主必须 `{#key projectKey}` 重建本组件。
  // 弹窗分两步：先选模式（单个任务 / 阶段链），再进对应表单。
  // wiki 文档页建任务是为了关联单个任务，传 allowChain={false} 跳过模式选择。
  interface Props {
    projectKey: string;
    open: boolean;
    onClose: () => void;
    /** 创建成功(含附件上传完毕)后回调,宿主据此关闭模态并刷新视图。
        阶段链模式下回传组内第一个任务——四个任务视图只取「关闭+刷新」语义,不读这个参数。 */
    onCreated: (task: TaskView) => void;
    /** 是否提供「阶段链」模式;false 时打开即单任务表单(如 wiki 文档页)。 */
    allowChain?: boolean;
    /** 打开时直进指定模式、跳过「选模式」步 —— 新手引导试建阶段链时传 'chain'。 */
    initialMode?: 'single' | 'chain';
  }

  let { projectKey, open, onClose, onCreated, allowChain = true, initialMode }: Props = $props();

  let step = $state<'pick' | 'single' | 'chain'>('single');

  let statuses = $state<ProjectStatus[]>([]);
  let members = $state<ProjectMember[]>([]);
  let periods = $state<Period[]>([]);
  let milestones = $state<Milestone[]>([]);
  // 下拉数据仅在首次打开时加载一次,之后切换视图/重开模态不重复请求。
  let loaded = false;
  let submitting = $state(false);
  // 创建模态的暂存附件:先本地排队(图片生成预览 URL),任务创建成功后逐个上传到新任务。
  // 描述输入框内嵌附件(与评论同款 FileComposer):暂存项带稳定 id 供宫格删除反查。
  type StagedFile = { id: string; file: File; previewUrl: string | null };
  let createFiles = $state<StagedFile[]>([]);
  let uploadPercent = $state<number | null>(null);
  let title = $state('');
  let description = $state('');
  let priority = $state('medium');
  let taskType = $state('feature');
  let assigneeId = $state<string | null>(null);
  let reviewerId = $state<string | null>(null);
  let startAt = $state('');
  let dueAt = $state('');
  let createStatusId = $state('');
  let createPeriodId = $state('');
  let createMilestoneId = $state('');

  // 负责人变化联动评审人：「谁拆解、谁验收」—— 派给别人又没填评审人时默认评审人 = 自己（可改）；
  // 指给自己则**不干预**（自己审自己无意义，评审给谁由人自己决定）。
  // 后端 `default_reviewer_id` 是同一条规则，主任务 / 子任务同一个口径，这里只是让人当场看见。
  function onAssigneeChange(value: string | null) {
    assigneeId = value;
    const me = meStore.current?.id ?? null;
    if (value && value !== me && !reviewerId) {
      reviewerId = me;
    }
  }

  // 幂等键（docs/21 第 3 层）：一次「提交意图」一个 key —— 提交失败后重试复用同一个，
  // 后端据此不会重复建任务（会回 409 + 已存在 task_key）；成功后作废，下次是新意图。
  let createRequestId = $state('');

  // —— 阶段链 ——
  // 链模板把一条需求线的标准阶段一次性生成为顺序阻塞的任务组;链不是实体,只是生成器。
  let chainTemplates = $state<ChainTemplate[]>([]);
  let chainTemplateKey = $state('');
  let chainPrefix = $state('');
  let chainPeriodIds = $state<string[]>([]);
  let chainMilestoneId = $state('');

  // 每次打开表单视为一次新意图：作废上一次残留的 key;并回到模式选择第一步。
  // initialMode 指定时直进对应表单（新手引导），否则照旧先选模式。
  $effect(() => {
    if (open) {
      createRequestId = '';
      step = initialMode ?? (allowChain ? 'pick' : 'single');
    }
  });

  const priorityName: Record<string, string> = { urgent: '紧急', high: '高', medium: '中', low: '低', none: '无' };
  const priorityOptions = Object.entries(priorityName).map(([value, label]) => ({ value, label }));
  // 与后端一致:超管/项目管理员豁免流转限制,可把任务直接建在完成列,普通成员下拉不出现该选项。
  const exempt = $derived(isFlowExempt(meStore.current, members));
  const creatableStatuses = $derived(exempt ? statuses : statuses.filter((status) => status.category !== 'done'));
  const creatableStatusOptions = $derived(creatableStatuses.map((status) => ({ value: status.id, label: status.name })));
  const createPeriodOptions = $derived(
    periods
      .filter((period) => period.status !== 'closed')
      .map((period) => ({ value: period.id, label: `${period.name}${period.status === 'active' ? '（开启中）' : ''}` }))
  );
  const createMilestoneOptions = $derived([
    { value: '', label: '未关联' },
    ...milestones.map((m) => ({ value: m.id, label: `${m.name}${m.due_date ? ` · ${m.due_date}` : ''}` }))
  ]);

  // 打开时清错误态并首载下拉数据;非首次打开时数据已在,沿用原行为重预选周期。
  // untrack 使 effect 只依赖 open, periods 晚到或表单输入不会触发重跑覆盖用户选择。
  $effect(() => {
    if (!open) return;
    untrack(() => {
      if (!loaded) {
        loaded = true;
        void loadRefs();
      } else {
        createPeriodId = preferredPeriod()?.id ?? '';
      }
    });
  });

  const preferredPeriod = () =>
    periods.find((period) => period.status === 'active') ?? periods.find((period) => period.status !== 'closed');

  async function loadRefs() {
    try {
      const [statusResponse, memberResponse, periodResponse, milestoneResponse, templateResponse] = await Promise.all([
        listStatuses(projectKey),
        listProjectMembers(projectKey),
        listPeriods(projectKey),
        listMilestones(projectKey),
        listChainTemplates()
      ]);
      statuses = statusResponse.data;
      members = memberResponse.data.items;
      periods = periodResponse.data.items;
      milestones = milestoneResponse.data.items;
      chainTemplates = templateResponse.data;
      if (!createStatusId && statuses[0]) createStatusId = statuses[0].id;
      if (!createPeriodId) createPeriodId = preferredPeriod()?.id ?? '';
      if (!chainTemplateKey && chainTemplates[0]) chainTemplateKey = chainTemplates[0].key;
      // 默认勾上进行中的周期：项目有开放周期时根任务必须带 period_ids。
      if (!chainPeriodIds.length) chainPeriodIds = periods.filter((p) => p.status === 'active').map((p) => p.id);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '表单数据加载失败');
    }
  }

  function toggleChainPeriod(id: string) {
    chainPeriodIds = chainPeriodIds.includes(id)
      ? chainPeriodIds.filter((v) => v !== id)
      : [...chainPeriodIds, id];
  }

  // 模板卡识别色:标准研发链=主色琥珀(主流程)、验收链=中性墨色,未命中的新模板回退墨色。
  // 刻意只用主色与中性色 —— 紫/teal 是任务类型徽章的专属语义色,不挪用;色彩身份是碳面+琥珀,不引入新色相。
  const CHAIN_TEMPLATE_ACCENTS: Record<string, string> = {
    standard_dev: 'var(--color-primary)',
    acceptance: 'var(--color-text-muted)'
  };
  function templateAccent(key: string): string {
    return CHAIN_TEMPLATE_ACCENTS[key] ?? 'var(--color-text-muted)';
  }

  async function submitChain() {
    const prefix = chainPrefix.trim();
    if (!prefix || !chainTemplateKey || submitting) return;
    submitting = true;
    try {
      const result = (
        await instantiateTaskChain(projectKey, {
          template: chainTemplateKey,
          title_prefix: prefix,
          period_ids: chainPeriodIds,
          milestone_id: chainMilestoneId || null
        })
      ).data;
      toast.success(`已生成阶段链「${result.chain_label}」，共 ${result.tasks.length} 个任务`);
      chainPrefix = '';
      // 见 Props.onCreated 注释:阶段链模式回传组内第一个任务。
      onCreated(result.tasks[0]);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '阶段链生成失败');
    } finally {
      submitting = false;
    }
  }

  function closeCreate() {
    // 上传中不许关,避免任务已建而附件传一半被静默丢弃。
    if (submitting) return;
    onClose();
  }

  const isImageFile = (file: File) => file.type.startsWith('image/') || /\.(png|jpe?g|gif|webp)$/i.test(file.name);

  // 粘贴的截图常重名(都叫 image.png),与已有暂存重名时在扩展名前追加序号便于区分。
  function uniqueStagedName(name: string, existing: StagedFile[]): string {
    if (!existing.some((item) => item.file.name === name)) return name;
    const dot = name.lastIndexOf('.');
    const stem = dot > 0 ? name.slice(0, dot) : name;
    const ext = dot > 0 ? name.slice(dot) : '';
    let seq = 2;
    while (existing.some((item) => item.file.name === `${stem}-${seq}${ext}`)) seq += 1;
    return `${stem}-${seq}${ext}`;
  }

  // 文件选择/粘贴共用同一条暂存通道:50MB 校验 + 图片生成预览 + 重名去重。
  function stageFiles(files: File[]) {
    const accepted: StagedFile[] = [];
    for (const raw of files) {
      if (raw.size > MAX_ATTACHMENT_BYTES) {
        toast.error(`${raw.name} 超过 50MB 上限`);
        continue;
      }
      const name = uniqueStagedName(raw.name, [...createFiles, ...accepted]);
      const file = name === raw.name ? raw : new File([raw], name, { type: raw.type });
      accepted.push({ id: crypto.randomUUID(), file, previewUrl: isImageFile(file) ? URL.createObjectURL(file) : null });
    }
    if (accepted.length) createFiles = [...createFiles, ...accepted];
  }

  function removeCreateFileById(id: string) {
    const item = createFiles.find((candidate) => candidate.id === id);
    if (!item) return;
    if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
    createFiles = createFiles.filter((candidate) => candidate.id !== id);
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!title.trim()) {
      toast.error('任务标题不能为空');
      return;
    }
    submitting = true;
    uploadPercent = null;
    let created: TaskView | null = null;
    try {
      if (!createRequestId) createRequestId = crypto.randomUUID();
      created = (await createTask(projectKey, {
        client_request_id: createRequestId,
        title: title.trim(),
        description: description.trim() || undefined,
        priority,
        task_type: taskType,
        status_id: createStatusId || undefined,
        assignee_id: assigneeId,
        reviewer_id: reviewerId,
        start_at: startAt ? new Date(startAt).toISOString() : undefined,
        due_at: dueAt ? new Date(dueAt).toISOString() : undefined,
        period_ids: createPeriodId ? [createPeriodId] : [],
        milestone_id: createMilestoneId || undefined
      })).data;
      // 任务已建 ⇒ 本次意图完成,作废幂等键。
      createRequestId = '';

      // 任务已建,暂存附件并行传到新任务;进度按各文件已传字节聚合展示在提交按钮上。
      const createdKey = created.task_key;
      const totalBytes = createFiles.reduce((sum, item) => sum + item.file.size, 0);
      const perFileBytes = createFiles.map(() => 0);
      const results = await Promise.allSettled(
        createFiles.map(({ file }, index) =>
          uploadTaskAttachmentResumable(createdKey, file, {
            onProgress: (progress) => {
              perFileBytes[index] = progress.uploadedBytes;
              const doneBytes = perFileBytes.reduce((sum, value) => sum + value, 0);
              uploadPercent = totalBytes > 0 ? Math.min(100, Math.floor((doneBytes / totalBytes) * 100)) : 100;
            }
          })
        )
      );
      const rejected = results.filter((result) => result.status === 'rejected');
      if (rejected.length) {
        const reason = rejected[0].status === 'rejected' && rejected[0].reason instanceof Error ? rejected[0].reason.message : '附件上传失败';
        throw new Error(rejected.length > 1 ? `${rejected.length} 个附件上传失败，首个原因：${reason}` : reason);
      }

      for (const item of createFiles) if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
      createFiles = [];
      title = '';
      description = '';
      taskType = 'feature';
      assigneeId = null;
      reviewerId = null;
      startAt = '';
      dueAt = '';
      createPeriodId = '';
      onCreated(created);
    } catch (error) {
      const message =
        error instanceof ApiClientError
          ? error.message
          : error instanceof Error && error.message
            ? error.message
            : '任务创建失败';
      // 任务创建成功但附件没传完:告知已建的编号,到详情页补传,避免用户重复建任务。
      toast.error(
        created
          ? `任务 ${created.task_key} 已创建，但附件上传失败：${message}。请到任务详情页补充上传。`
          : message
      );
    } finally {
      submitting = false;
      uploadPercent = null;
    }
  }
</script>

<Modal {open} title="新建任务" width={640} onClose={closeCreate}>
  {#if step === 'pick'}
    <div class="mode-cards">
      <button class="mode-card mode-single" type="button" onclick={() => (step = 'single')}>
        <strong>单个任务</strong>
        <small>创建一个独立任务</small>
        <span class="mode-fit">适用：零散、独立推进的工作</span>
      </button>
      <button class="mode-card mode-chain" type="button" onclick={() => (step = 'chain')}>
        <strong>阶段链</strong>
        <small>按模板一次生成带依赖关系的阶段任务</small>
        <span class="mode-fit">适用：阶段固定、前后依赖的流程性工作</span>
      </button>
    </div>
  {:else if step === 'chain'}
    <div class="form-stack">
      <div class="chain-field">
        <span>模板</span>
        <div class="chain-templates">
          {#each chainTemplates as template (template.key)}
            <label class="chain-template" class:checked={chainTemplateKey === template.key} style="--accent: {templateAccent(template.key)}">
              <input type="radio" name="chain-template" value={template.key} bind:group={chainTemplateKey} />
              <strong>{template.name}</strong>
              <span class="chain-stages">
                {#each template.stages as stage, i (stage.suffix)}
                  {#if i > 0}<span class="chain-arrow" title={stage.deps?.includes(i - 1) ? '依赖上一阶段' : '并行分支：依赖更早阶段'}>{stage.deps?.includes(i - 1) ? '→' : '⇢'}</span>{/if}
                  <span class="chain-stage">{stage.suffix}</span>
                {/each}
              </span>
            </label>
          {/each}
        </div>
      </div>
      <label class="chain-field">
        <span>标题前缀</span>
        <input class="field" type="text" bind:value={chainPrefix} placeholder="如：用户登录" maxlength={60} />
      </label>
      {#if createPeriodOptions.length}
        <div class="chain-field">
          <span>周期</span>
          <div class="chain-periods">
            {#each periods.filter((p) => p.status !== 'closed') as period (period.id)}
              <label class="chain-period" class:checked={chainPeriodIds.includes(period.id)}>
                <input
                  type="checkbox"
                  checked={chainPeriodIds.includes(period.id)}
                  onchange={() => toggleChainPeriod(period.id)}
                />
                {period.name}
              </label>
            {/each}
          </div>
        </div>
      {/if}
      {#if milestones.length}
        <label class="chain-field">
          <span>里程碑</span>
          <Dropdown
            value={chainMilestoneId}
            options={createMilestoneOptions}
            ariaLabel="里程碑"
            class="boxed"
            placeholder="选择里程碑"
            onselect={(value) => (chainMilestoneId = value)}
          />
        </label>
      {/if}
    </div>
  {:else}
  <form id="create-task-form" class="form-stack" onsubmit={submit}>
    <label>
      <span>标题 <em>*</em></span>
      <input class="field" bind:value={title} maxlength="200" placeholder="输入任务标题，例如：完成权限模型评审" aria-label="任务标题" />
    </label>
    <!-- 描述与附件一体(与评论同款):附件宫格内嵌输入框顶部,📎 入口与粘贴上传都在输入框里,
         暂存项创建成功后随任务上传。提交走弹窗底部按钮,故不传 onSubmit(底栏不渲染提交按钮)。
         label 必须 for 到 textarea:否则附件卡的删除按钮会抢走 label 焦点转发,点卡片=误删第一张附件。 -->
    <label for="task-create-desc">
      <span>描述</span>
      <FileComposer
        value={description}
        onchange={(v) => (description = v)}
        inputId="task-create-desc"
        rows={6}
        placeholder="补充任务背景、范围或验收标准（可选）；可直接粘贴截图 / 文件作为附件"
        ariaLabel="任务描述"
        files={createFiles.map((item) => ({ id: item.id, name: item.file.name, size: item.file.size, url: item.previewUrl ?? undefined, mime: item.file.type }))}
        onFiles={stageFiles}
        onRemoveFile={removeCreateFileById}
        onRemoveUpload={() => {}}
        boxed
      />
    </label>
    <div class="form-row">
      <label>
        <span>类型</span>
        <Dropdown value={taskType} options={taskTypeOptions} ariaLabel="任务类型" class="boxed" onselect={(value) => (taskType = value)} />
      </label>
      <label>
        <span>优先级</span>
        <Dropdown value={priority} options={priorityOptions} ariaLabel="优先级" class="boxed" onselect={(value) => (priority = value)} />
      </label>
    </div>
    <div class="form-row">
      <label>
        <span>初始状态</span>
        <Dropdown value={createStatusId} options={creatableStatusOptions} ariaLabel="初始状态" class="boxed" onselect={(value) => (createStatusId = value)} />
      </label>
      <!-- 周期选择器常显:无可用周期时置灰并提示,避免被误认为功能消失 -->
      <label>
        <span>所属周期</span>
        <Dropdown
          value={createPeriodId}
          options={createPeriodOptions}
          ariaLabel="所属周期"
          class="boxed"
          disabled={createPeriodOptions.length === 0}
          placeholder={createPeriodOptions.length === 0 ? '暂无可关联的周期' : '选择周期'}
          onselect={(value) => (createPeriodId = value)}
        />
      </label>
      <label>
        <span>所属里程碑</span>
        <Dropdown
          value={createMilestoneId}
          options={createMilestoneOptions}
          ariaLabel="所属里程碑"
          class="boxed"
          placeholder="选择里程碑"
          onselect={(value) => (createMilestoneId = value)}
        />
      </label>
    </div>
    <div class="form-row">
      <label>
        <span>负责人</span>
        <MemberPicker value={assigneeId} {members} onchange={onAssigneeChange} ariaLabel="负责人" class="boxed" />
      </label>
      <label>
        <span>评审人</span>
        <MemberPicker value={reviewerId} {members} onchange={(value) => (reviewerId = value)} ariaLabel="评审人" class="boxed" />
      </label>
    </div>
    <div class="form-row">
      <label>
        <span>开始时间</span>
        <DatePicker value={startAt || null} ariaLabel="开始时间" class="boxed" onchange={(iso) => (startAt = iso ?? '')} />
      </label>
      <label>
        <span>截止时间</span>
        <DatePicker value={dueAt || null} ariaLabel="截止时间" class="boxed" onchange={(iso) => (dueAt = iso ?? '')} />
      </label>
    </div>
  </form>
  {/if}
  {#snippet footer()}
    {#if step === 'pick'}
      <button class="btn btn-secondary" type="button" onclick={closeCreate}>取消</button>
    {:else if step === 'chain'}
      <button class="mode-back" type="button" onclick={() => (step = 'pick')} disabled={submitting}>‹ 重选模式</button>
      <button class="btn btn-secondary" type="button" onclick={closeCreate} disabled={submitting}>取消</button>
      <button class="btn btn-primary" type="button" onclick={submitChain} disabled={submitting || !chainPrefix.trim() || !chainTemplateKey}>
        {submitting ? '生成中…' : '生成阶段链'}
      </button>
    {:else}
      {#if allowChain}
        <button class="mode-back" type="button" onclick={() => (step = 'pick')} disabled={submitting}>‹ 重选模式</button>
      {/if}
      <button class="btn btn-secondary" type="button" onclick={closeCreate} disabled={submitting}>取消</button>
      <button class="btn btn-primary" type="submit" form="create-task-form" disabled={submitting}>
        {submitting ? (uploadPercent !== null ? `上传附件中 ${uploadPercent}%` : '创建中…') : '创建任务'}
      </button>
    {/if}
  {/snippet}
</Modal>

<style>
  .form-stack label > span { color: var(--color-text-secondary); font-size: 13px; font-weight: 500; }
  .form-stack em { color: var(--color-danger); font-style: normal; }
  .form-stack input { width: 100%; min-width: 0; }
  .form-row { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }

  /* —— 模式选择:两张卡平等中立,不预设倾向;hover 统一出主色描边+浅底(站内通用选择语言)。 —— */
  .mode-cards { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .mode-card { display: grid; gap: 6px; justify-items: start; padding: 16px 14px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); background: transparent; text-align: left; cursor: pointer; transition: border-color var(--transition-fast), background var(--transition-fast); }
  .mode-card:hover { border-color: var(--color-primary); background: var(--color-primary-soft); }
  .mode-card strong { font-size: 14px; color: var(--color-text); }
  .mode-card small { font-size: 12px; color: var(--color-text-muted); }
  .mode-fit { margin-top: 2px; padding: 2px 8px; border: 1px solid var(--color-border-weak); border-radius: 999px; color: var(--color-text-muted); font-size: 11px; line-height: 1.5; }
  .mode-card.mode-chain .mode-fit { border-color: transparent; background: color-mix(in srgb, var(--color-primary) 12%, transparent); color: var(--color-primary); }
  .mode-back { margin-right: auto; border: 0; background: transparent; color: var(--color-text-muted); font-size: 13px; cursor: pointer; }
  .mode-back:hover:not(:disabled) { color: var(--color-primary-strong); }
  .mode-back:disabled { opacity: 0.5; cursor: not-allowed; }

  /* —— 阶段链:模板卡统一 1px 描边,选中态=整圈主色描边+浅底(与 chain-period 同款);
        模板身份(--accent 由 templateAccent 按模板 key 注入)由阶段 pill 的淡色承担,不再用左条。 —— */
  .chain-field { display: grid; gap: 6px; font-size: 13px; color: var(--color-text-secondary); font-weight: 500; }
  .chain-templates { display: grid; gap: 8px; }
  .chain-template { --accent: var(--color-text-muted); display: grid; gap: 5px; padding: 10px 12px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); cursor: pointer; font-weight: 400; transition: border-color var(--transition-fast), background var(--transition-fast); }
  /* hover 只用深一点的普通边框(选中态才是主色边框+浅底,两个通道分开,避免同时两个"亮框") */
  .chain-template:hover { border-color: var(--color-border); }
  .chain-template.checked { border-color: var(--color-primary); background: var(--color-primary-soft); }
  .chain-template input { display: none; }
  .chain-template strong { font-size: 13px; color: var(--color-text); }
  .chain-stages { display: flex; flex-wrap: wrap; align-items: center; gap: 5px; font-size: 12px; color: var(--color-text-muted); }
  .chain-stage { padding: 1px 8px; border-radius: 999px; background: color-mix(in srgb, var(--accent) 14%, transparent); color: var(--color-text-secondary); }
  .chain-periods { display: flex; flex-wrap: wrap; gap: 6px; }
  .chain-period { display: inline-flex; align-items: center; padding: 3px 12px; border: 1px solid var(--color-border-weak); border-radius: 999px; font-size: 12px; color: var(--color-text); cursor: pointer; font-weight: 400; }
  .chain-period.checked { border-color: var(--color-primary); background: color-mix(in srgb, var(--color-primary) 8%, transparent); }
  .chain-period input { display: none; }

  @media (max-width: 900px) {
    .form-row { grid-template-columns: 1fr; }
    .mode-cards { grid-template-columns: 1fr; }
  }
</style>
