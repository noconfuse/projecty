<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';
  import { ApiClientError, isVersionConflict } from '$lib/api/client';
  import { getProject, updateProject, archiveProject, restoreProject, deleteProject, listProjectMembers, listStatuses, createStatus, updateStatus, deleteStatus, reorderStatuses, getProjectRepo, setProjectRepo } from '$lib/api/projects';
  import { saveAsTemplate } from '$lib/api/templates';
  import { listProjectFields, createProjectField, deleteProjectField } from '$lib/api/custom_fields';
  import { getOrgTree } from '$lib/api/departments';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import TransitionRuleEditor from '$lib/components/rules/TransitionRuleEditor.svelte';
  import Tour, { type TourStep } from '$lib/components/Tour.svelte';
  import { updateOnboarding } from '$lib/api/auth';
  import type { CustomFieldType, DepartmentView, ProjectView, FieldDefinitionView, ProjectMember, ProjectStatus } from '$lib/api/types';

  // 本页是「项目配置的展示」:页面里不放常驻表单,所有修改都从右上角的按钮开弹窗。
  // 弹窗表单写法与全站其余 16 处一致 —— <Modal> + <form id="…" class="form-stack">
  // + footer 里 type="submit" form="…"。

  const projectKey = $derived(String(page.params.projectKey ?? ''));
  let project = $state<ProjectView | null>(null);

  // 权限:当前用户是否为该项目 manager 或超管
  let members = $state<ProjectMember[]>([]);
  const canEdit = $derived.by(() => {
    if (meStore.isAdmin) return true;
    const meId = meStore.current?.id;
    if (!meId) return false;
    return members.some((m) => m.user_id === meId && m.role === 'manager' && !m.revoked_at);
  });

  // 主责部门(只读展示):项目只带 `primary_department_id`,名字要自己查。
  let departments = $state<DepartmentView[]>([]);
  let departmentsLoaded = $state(false);
  const primaryDepartmentLabel = $derived.by(() => {
    const id = project?.primary_department_id;
    if (!id) return '未设置';
    const hit = departments.find((d) => d.id === id)?.name;
    if (hit) return hit;
    // 取不到名字有两种可能:部门已被删除,或部门列表没取到 —— 不编造,分开说。
    return departmentsLoaded ? '（部门已删除）' : '—';
  });
  // 编辑弹窗的下拉选项:按层级路径展示（如「研发 / 平台组」）,未设置项置顶。
  const departmentOptions = $derived([
    { value: '', label: '未设置' },
    ...departments
      .filter((d) => !d.deleted_at)
      .map((d) => ({ value: d.id, label: d.path_names.length ? d.path_names.join(' / ') : d.name })),
  ]);

  // 基本信息
  let editOpen = $state(false);
  let editName = $state('');
  let editDescription = $state('');
  let editDepartmentId = $state('');
  let saving = $state(false);

  // 代码仓库（只读展示 + 管理员设置弹窗）
  let repoUrl = $state<string | null>(null);
  let repoOpen = $state(false);
  let editRepoUrl = $state('');
  let repoSaving = $state(false);

  // 项目模板
  let templateOpen = $state(false);
  let tplName = $state('');
  let tplDesc = $state('');
  let tplSaving = $state(false);

  // 看板列
  let statuses = $state<ProjectStatus[]>([]);
  let statusOpen = $state(false);
  let editingStatus = $state<ProjectStatus | null>(null); // null = 新增
  let statusForm = $state({ name: '', category: 'todo' });
  let statusSaving = $state(false);

  // 短标签 —— 状态列表里显示类别胶囊、新增/编辑弹窗的下拉选项共用
  const CATEGORY_LABEL: Record<string, string> = { todo: '待办', active: '进行中', review: '评审中', done: '已完成', canceled: '已取消' };
  const CATEGORY_OPTIONS = Object.keys(CATEGORY_LABEL).map((value) => ({ value, label: CATEGORY_LABEL[value] }));
  function pickStatusCategory(value: string) {
    statusForm.category = value;
  }

  // 自定义字段
  let fields = $state<FieldDefinitionView[]>([]);
  let fieldsLoading = $state(true);
  let fieldOpen = $state(false);
  let newField = $state({
    field_key: '',
    field_name: '',
    field_type: 'text' as CustomFieldType,
    options: '',
    is_required: false
  });
  let fieldSaving = $state(false);

  // 类型胶囊显示中文 —— 英文枚举是给 API 看的,不该出现在界面上。
  const FIELD_TYPE_LABEL: Record<CustomFieldType, string> = {
    text: '文本',
    number: '数字',
    single_select: '单选',
    multi_select: '多选'
  };
  // 下拉选项直接由上面那份标签表派生,顺序与声明一致(文本 / 数字 / 单选 / 多选)。
  const FIELD_TYPE_OPTIONS = (Object.keys(FIELD_TYPE_LABEL) as CustomFieldType[]).map((value) => ({
    value,
    label: FIELD_TYPE_LABEL[value]
  }));
  // Dropdown 的 onselect 回调给的是 string;收口到这里断言一次,免得在模板里撒 as。
  function pickFieldType(value: string) {
    newField.field_type = value as CustomFieldType;
  }
  const isSelectType = $derived(
    newField.field_type === 'single_select' || newField.field_type === 'multi_select'
  );

  onMount(async () => {
    // ⚠️ 顺序有意为之:先取 members,再赋 project。
    // 本页所有写入口都由 `canEdit`(依赖 members)门禁,而 `{#if project}` 一旦成立就会渲染。
    // 若先赋 project,首帧 canEdit 还是 false(manage 按钮闪一下再出现);反过来则首帧即正确。
    try {
      members = (await listProjectMembers(projectKey)).data.items;
    } catch { /* 忽略:取不到成员列表时 canEdit 保持 false(宁可少显示入口) */ }
    // 主责部门名要查部门列表 ⇒ 与 members 同理先取它,`{#if project}` 一成立就显示对,
    // 否则会先闪一下「（部门已删除）」。数据源是 `org-tree`(**全公司**,任何登录用户可调),
    // **不是** `listDepartments()` —— 后者对非超管只有自己那棵子树,查不到会把 UUID 打出来
    // （`members/+page.svelte` 踩过这个坑,用户 2026-10-08 报）。
    try {
      departments = (await getOrgTree()).data.departments;
    } catch { /* 忽略:取不到时主责部门显示为「—」 */ } finally {
      departmentsLoaded = true;
    }
    try {
      project = (await getProject(projectKey)).data;
    } catch (e) {
      toastErr(e, '项目加载失败');
    }
    try {
      repoUrl = (await getProjectRepo(projectKey)).data.remote_url;
    } catch { /* 忽略:取不到仓库地址时显示空态 */ }
    try {
      fields = (await listProjectFields(projectKey)).data;
    } catch { /* 忽略:不是所有项目都有字段 */ }
    fieldsLoading = false;
    try {
      statuses = (await listStatuses(projectKey)).data;
    } catch { /* 忽略:状态列表取不到时分区显示空态 */ }
  });

  function openEdit() {
    if (!canEdit) return;
    editOpen = true;
    editName = project?.name ?? '';
    editDescription = project?.description ?? '';
    editDepartmentId = project?.primary_department_id ?? '';
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!canEdit || !project) return;
    if (!editName.trim()) { toast.error('项目名称不能为空'); return; }
    saving = true;
    try {
      project = (await updateProject(projectKey, {
        name: editName.trim(),
        description: editDescription,
        primary_department_id: editDepartmentId || null,
        // 乐观锁（docs/21）：带上读到的 updated_at，版本已前进会被后端 409 拒绝。
        expected_updated_at: project.updated_at,
      })).data;
      editOpen = false;
    } catch (e) {
      if (isVersionConflict(e)) {
        toast.error('项目已被他人修改，已为你刷新最新数据，请重试');
        project = (await getProject(projectKey)).data;
      } else {
        toastErr(e, '保存失败');
      }
    } finally {
      saving = false;
    }
  }

  function openRepo() {
    if (!canEdit) return;
    editRepoUrl = repoUrl ?? '';
    repoOpen = true;
  }

  async function saveRepo(event: SubmitEvent) {
    event.preventDefault();
    if (!canEdit) return;
    if (!editRepoUrl.trim()) { toast.error('仓库地址不能为空'); return; }
    repoSaving = true;
    try {
      repoUrl = (await setProjectRepo(projectKey, editRepoUrl.trim())).data.remote_url;
      repoOpen = false;
    } catch (e) {
      toastErr(e, '保存失败');
    } finally {
      repoSaving = false;
    }
  }

  async function toggleArchive() {
    if (!canEdit) return;
    try {
      project = (await (project?.archived_at ? restoreProject(projectKey) : archiveProject(projectKey))).data;
    } catch (e) {
      toastErr(e, '操作失败');
    }
  }

  async function remove() {
    if (!canEdit) return;
    if (!(await confirmDialog({ title: '删除项目', message: `确定删除项目 ${projectKey} 吗？删除后可在回收站恢复。`, confirmLabel: '删除', danger: true }))) return;
    try {
      await deleteProject(projectKey, '用户在项目设置中删除');
      await goto('/projects');
    } catch (e) {
      toastErr(e, '删除项目失败');
    }
  }

  // 项目模板
  function openTemplate() {
    if (!canEdit) return;
    templateOpen = true;
    tplName = project?.name ?? '';
    tplDesc = '';
  }

  async function submitTemplate(event: SubmitEvent) {
    event.preventDefault();
    if (!canEdit) return;
    if (!tplName.trim()) { toast.error('模板名称不能为空'); return; }
    tplSaving = true;
    try {
      await saveAsTemplate(projectKey, { name: tplName.trim(), description: tplDesc.trim() || undefined });
      templateOpen = false;
      // 这一处没有可回看的页面状态(模板存在别处),所以关窗后给一条 toast 兜底。
      toast.success('模板已保存');
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '保存模板失败');
    } finally {
      tplSaving = false;
    }
  }

  // 自定义字段
  function openFieldForm() {
    if (!canEdit) return;
    fieldOpen = true;
    newField = { field_key: '', field_name: '', field_type: 'text', options: '', is_required: false };
  }

  async function submitField(event: SubmitEvent) {
    event.preventDefault();
    if (!canEdit) return;
    const key = newField.field_key.trim();
    const name = newField.field_name.trim();
    if (!name) { toast.error('请填写显示名称'); return; }
    if (!key) { toast.error('请填写字段 Key'); return; }
    fieldSaving = true;
    try {
      let opts: unknown = undefined;
      if (isSelectType && newField.options.trim()) {
        opts = newField.options.split(',').map((s) => s.trim()).filter(Boolean);
      }
      const res = await createProjectField(projectKey, {
        field_key: key,
        field_name: name,
        field_type: newField.field_type,
        options: opts,
        is_required: newField.is_required,
        // 排序不再让用户填:后端 sort_order 是可选字段,不传按创建顺序,
        // 而产品里本来就没有拖拽排序的界面 —— 填了也看不出效果。
        sort_order: fields.length
      });
      fields = [...fields, res.data].sort((a, b) => a.sort_order - b.sort_order);
      fieldOpen = false;
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '创建字段失败');
    } finally {
      fieldSaving = false;
    }
  }

  async function removeField(field: FieldDefinitionView) {
    if (!canEdit) return;
    if (!(await confirmDialog({ title: '删除自定义字段', message: `确定删除字段「${field.field_name}」(${field.field_key})？该字段的所有任务值会一起清除。`, confirmLabel: '删除', danger: true }))) return;
    try {
      await deleteProjectField(projectKey, field.id);
      fields = fields.filter((f) => f.id !== field.id);
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '删除失败');
    }
  }

  // 看板列
  function openStatusForm(status?: ProjectStatus) {
    if (!canEdit) return;
    editingStatus = status ?? null;
    statusForm = { name: status?.name ?? '', category: status?.category ?? 'todo' };
    statusOpen = true;
  }

  async function submitStatus(event: SubmitEvent) {
    event.preventDefault();
    if (!canEdit) return;
    const name = statusForm.name.trim();
    if (!name) { toast.error('请填写名称'); return; }
    statusSaving = true;
    try {
      if (editingStatus) {
        await updateStatus(projectKey, editingStatus.id, { name, category: statusForm.category, expected_updated_at: editingStatus.updated_at });
      } else {
        await createStatus(projectKey, { name, category: statusForm.category });
      }
      statuses = (await listStatuses(projectKey)).data;
      statusOpen = false;
    } catch (e) {
      if (isVersionConflict(e)) {
        toast.error('看板列已被他人修改，已为你刷新最新数据，请重试');
        statuses = (await listStatuses(projectKey)).data;
      } else {
        toast.error(e instanceof ApiClientError ? e.message : '保存失败');
      }
    } finally {
      statusSaving = false;
    }
  }

  async function moveStatus(status: ProjectStatus, direction: -1 | 1) {
    if (!canEdit) return;
    const index = statuses.findIndex((s) => s.id === status.id);
    const target = index + direction;
    if (index < 0 || target < 0 || target >= statuses.length) return;
    const next = [...statuses];
    [next[index], next[target]] = [next[target], next[index]];
    statuses = next; // 先本地换位,失败再整体回拉
    try {
      statuses = (await reorderStatuses(projectKey, next.map((s) => s.id))).data;
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '排序失败');
      statuses = (await listStatuses(projectKey)).data;
    }
  }

  async function removeStatus(status: ProjectStatus) {
    if (!canEdit) return;
    if (!(await confirmDialog({ title: '删除看板列', message: `确定删除「${status.name}」吗？`, confirmLabel: '删除', danger: true }))) return;
    try {
      statuses = (await deleteStatus(projectKey, status.id)).data;
    } catch (e) {
      // 后端会拦截:默认列/最后一列/列上还有任务,直接把原因亮出来
      toast.error(e instanceof ApiClientError ? e.message : '删除失败');
    }
  }

  // 首次进入设置页的导览(每用户一次,进度存 onboarding_state.tours.project_settings)。
  // 等项目 tab 导览播完再播,避免两层遮罩叠加。
  let tourClosed = $state(false);
  const toursState = $derived(((meStore.current?.onboarding_state ?? {}).tours ?? {}) as Record<string, unknown>);
  const tourSteps = $derived.by((): TourStep[] => {
    const steps: TourStep[] = [
      { selector: '[data-tour="statuses"]', title: '看板列 = 任务状态', body: '列可增删改、上下移排序；新建任务进入标记「默认」的列。', placement: 'bottom' },
      { selector: '[data-tour="rules"]', title: '流转规则', body: '约束状态怎么流：比如「评审中 → 已完成」可要求负责人确认，防止跳步。', placement: 'bottom' },
      { selector: '[data-tour="fields"]', title: '自定义字段', body: '为任务补充项目专属的字段，如「严重程度」「负责人部门」；字段 Key 创建后不可修改，选择/多选类型需先定义选项。', placement: 'bottom' },
    ];
    return steps;
  });
  const tourVisible = $derived(Boolean(project) && Boolean(toursState.project) && !toursState.project_settings && !tourClosed);

  async function finishTour() {
    tourClosed = true;
    try {
      meStore.set((await updateOnboarding({ tours: { ...toursState, project_settings: true } })).data);
    } catch { /* 写入失败则下次进入重播,不阻塞 */ }
  }
</script>

{#if project}
  <div class="page-grid">
    <section class="workspace-card">
      <div class="card-head">
        <h2>基本信息</h2>
        {#if canEdit}
          <div class="head-actions">
            <button class="btn btn-secondary btn-sm" type="button" onclick={openEdit}>编辑</button>
            <button class="btn btn-secondary btn-sm" type="button" onclick={openTemplate}>另存为模板</button>
          </div>
        {/if}
      </div>
      <dl class="kv-list">
        <div><dt>项目名称</dt><dd>{project.name}</dd></div>
        <div><dt>项目 Key</dt><dd><code>{project.project_key}</code></dd></div>
        <div><dt>主责部门</dt><dd>{primaryDepartmentLabel}</dd></div>
        <div class="block"><dt>描述</dt><dd>{project.description || '未填写'}</dd></div>
      </dl>
    </section>

    <section class="workspace-card">
      <div class="card-head">
        <h2>代码仓库</h2>
        {#if canEdit}
          <button class="btn btn-secondary btn-sm" type="button" onclick={openRepo}>{repoUrl ? '编辑' : '设置'}</button>
        {/if}
      </div>
      {#if repoUrl}
        <dl class="kv-list">
          <div><dt>仓库地址</dt><dd><code class="repo-url">{repoUrl}</code></dd></div>
        </dl>
      {:else}
        <p class="repo-empty">未设置</p>
      {/if}
    </section>

    <section class="workspace-card" data-tour="statuses">
      <div class="card-head">
        <h2>看板列</h2>
        {#if canEdit}
          <button class="btn btn-secondary btn-sm" type="button" onclick={() => openStatusForm()}>＋ 新增列</button>
        {/if}
      </div>

      {#if statuses.length === 0}
        <EmptyState title="当前项目还没有看板列" icon="clipboard" size="sm" actionLabel={canEdit ? '新增第一列' : undefined} onAction={() => openStatusForm()} />
      {:else}
        <div class="status-list">
          {#each statuses as status, index (status.id)}
            <div class="status-row">
              <div class="status-info">
                <StatusBadge name={status.name} category={status.category} />
                <span class="status-meta">{CATEGORY_LABEL[status.category] ?? status.category}</span>
                {#if status.is_default}<span class="badge default">默认</span>{/if}
              </div>
              {#if canEdit}
                <div class="status-actions">
                  <button class="row-action" type="button" disabled={index === 0} onclick={() => moveStatus(status, -1)} aria-label="上移">↑</button>
                  <button class="row-action" type="button" disabled={index === statuses.length - 1} onclick={() => moveStatus(status, 1)} aria-label="下移">↓</button>
                  <button class="row-action" type="button" onclick={() => openStatusForm(status)}>编辑</button>
                  {#if !status.is_default}
                    <button class="row-action danger" type="button" onclick={() => removeStatus(status)}>删除</button>
                  {/if}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </section>

    <div data-tour="rules">
      <TransitionRuleEditor projectId={project.id} projectKey={projectKey} canEdit={canEdit} />
    </div>

    <section class="workspace-card" data-tour="fields">
      <div class="card-head">
        <h2>自定义字段定义</h2>
        {#if canEdit}
          <button class="btn btn-secondary btn-sm" type="button" onclick={openFieldForm}>＋ 新增字段</button>
        {/if}
      </div>

      {#if fieldsLoading}
        <LoadingState label="正在加载字段…" minHeight={140} />
      {:else if fields.length === 0}
        <EmptyState
          title="当前项目还没有自定义字段"
          icon="clipboard"
          size="sm"
          actionLabel={canEdit ? '新增第一个字段' : undefined}
          onAction={openFieldForm}
        />
      {:else}
        <div class="field-list">
          {#each fields as field (field.id)}
            <div class="field-row">
              <div class="field-info">
                <div class="field-primary">
                  <strong>{field.field_name}</strong>
                  <code class="field-key">{field.field_key}</code>
                  <span class="field-type type-{field.field_type}">{FIELD_TYPE_LABEL[field.field_type] ?? field.field_type}</span>
                  {#if field.is_required}<span class="badge required">必填</span>{/if}
                </div>
                {#if field.options && Array.isArray(field.options)}
                  <div class="field-options">{#each field.options as opt (opt)}<span class="opt-chip">{opt}</span>{/each}</div>
                {/if}
              </div>
              {#if canEdit}
                <button class="field-delete" type="button" onclick={() => removeField(field)}>删除</button>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </section>

    {#if canEdit}
      <section class="workspace-card danger-zone">
        <div class="card-head"><h2>危险操作</h2></div>
        <div class="danger-actions">
          <button class="btn btn-secondary" onclick={toggleArchive}>{project.archived_at ? '恢复项目' : '归档项目'}</button>
          <button class="btn btn-secondary danger" onclick={remove}>删除项目</button>
        </div>
      </section>
    {/if}
  </div>
{:else}
  <LoadingState label="正在加载项目…" />
{/if}

<Tour steps={tourSteps} visible={tourVisible} onFinish={() => void finishTour()} />

<Modal open={editOpen} title="编辑基本信息" width={480} onClose={() => (editOpen = false)}>
  <form id="project-edit-form" class="form-stack" onsubmit={save}>
    <label>
      <span>项目名称</span>
      <input class="field" bind:value={editName} placeholder="例如 命网 FateMesh" />
    </label>
    <label>
      <span>项目 Key</span>
      <input class="field" value={project?.project_key ?? ''} disabled />
    </label>
    <label>
      <span>主责部门</span>
      <Dropdown
        class="boxed"
        value={editDepartmentId}
        options={departmentOptions}
        ariaLabel="主责部门"
        onselect={(v) => (editDepartmentId = v)}
      />
    </label>
    <label>
      <span>描述</span>
      <textarea class="field" bind:value={editDescription} rows="4" placeholder="可选"></textarea>
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (editOpen = false)} disabled={saving}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-edit-form" disabled={saving}>
      {saving ? '保存中…' : '保存修改'}
    </button>
  {/snippet}
</Modal>

<Modal open={repoOpen} title="设置代码仓库" width={520} onClose={() => (repoOpen = false)}>
  <form id="project-repo-form" class="form-stack" onsubmit={saveRepo}>
    <label>
      <span>仓库地址</span>
      <input class="field" bind:value={editRepoUrl} placeholder="git@host:owner/repo.git" />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (repoOpen = false)} disabled={repoSaving}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-repo-form" disabled={repoSaving}>
      {repoSaving ? '保存中…' : '保存'}
    </button>
  {/snippet}
</Modal>

<Modal open={templateOpen} title="另存为模板" width={440} onClose={() => (templateOpen = false)}>
  <form id="project-template-form" class="form-stack" onsubmit={submitTemplate}>
    <label>
      <span>模板名称</span>
      <input class="field" bind:value={tplName} placeholder="例如 研发标准流程 v2" />
    </label>
    <label>
      <span>模板描述</span>
      <input class="field" bind:value={tplDesc} placeholder="可选" />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (templateOpen = false)} disabled={tplSaving}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-template-form" disabled={tplSaving}>
      {tplSaving ? '保存中…' : '保存模板'}
    </button>
  {/snippet}
</Modal>

<Modal open={fieldOpen} title="新增自定义字段" width={520} onClose={() => (fieldOpen = false)}>
  <form id="project-field-form" class="form-stack" onsubmit={submitField}>
    <label>
      <span>显示名称</span>
      <input class="field" bind:value={newField.field_name} placeholder="例如 严重程度" />
    </label>
    <label>
      <span>字段 Key</span>
      <input class="field" bind:value={newField.field_key} placeholder="例如 severity" pattern="[a-zA-Z0-9_]+" />
      <small class="hint">英文标识，创建后不可修改</small>
    </label>
    <label>
      <span>类型</span>
      <Dropdown
        value={newField.field_type}
        options={FIELD_TYPE_OPTIONS}
        ariaLabel="自定义字段类型"
        class="boxed"
        onselect={pickFieldType}
      />
    </label>
    {#if isSelectType}
      <label>
        <span>选项</span>
        <input class="field" bind:value={newField.options} placeholder="P0, P1, P2, P3" />
        <small class="hint">用逗号分隔</small>
      </label>
    {/if}
    <label class="checkbox-label"><input class="field" type="checkbox" bind:checked={newField.is_required} /> 必填字段</label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (fieldOpen = false)} disabled={fieldSaving}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-field-form" disabled={fieldSaving}>
      {fieldSaving ? '创建中…' : '创建字段'}
    </button>
  {/snippet}
</Modal>

<Modal open={statusOpen} title={editingStatus ? '编辑看板列' : '新增看板列'} width={440} onClose={() => (statusOpen = false)}>
  <form id="project-status-form" class="form-stack" onsubmit={submitStatus}>
    <label>
      <span>名称</span>
      <input class="field" bind:value={statusForm.name} placeholder="例如 待验证" />
    </label>
    <label>
      <span>类别</span>
      <Dropdown
        value={statusForm.category}
        options={CATEGORY_OPTIONS}
        ariaLabel="看板列类别"
        class="boxed"
        onselect={pickStatusCategory}
      />
      <small class="hint">
        同一类别可以有多个状态列（比如「开发中」「联调」都归到「进行中」）
      </small>
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (statusOpen = false)} disabled={statusSaving}>取消</button>
    <button class="btn btn-primary" type="submit" form="project-status-form" disabled={statusSaving}>
      {statusSaving ? '保存中…' : editingStatus ? '保存修改' : '新增列'}
    </button>
  {/snippet}
</Modal>

<style>
  /* 分区标题 + 右上操作 */
  .card-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 10px; }
  /* 头部有多个操作按钮时(基本信息:编辑 + 另存为模板)成组右对齐 */
  .head-actions { display: flex; gap: 8px; }
  .workspace-card h2 { margin: 0; font-size: 14px; font-weight: 500; }

  /* 配置展示:行式清单 —— 样式已提升到 components.css 的 .kv-list(左灰标签 / 右值 / 细弱分隔线),
     个人设置页与这里共用同一份。长文本(描述)那行加 .block:标签在上、值在下。
     刻意不用 departments/[departmentId] 的 .info-list 卡片网格:那种 150px 定宽格子
     装不下「描述」这类长文本,会被挤成竖排。 */

  /* 代码仓库地址：长 URL 允许折行，不撑破卡片 */
  .repo-url { font-family: var(--font-mono); font-size: 12px; word-break: break-all; }
  .repo-empty { margin: 0; color: var(--color-text-muted); font-size: 13px; }

  /* 自定义字段列表 */
  .field-list { display: grid; }
  .field-row { display: flex; align-items: flex-start; gap: 12px; padding: 10px 4px; border-bottom: 1px solid var(--color-border-weak); transition: background-color var(--transition-fast); }
  .field-row:last-child { border-bottom: 0; }
  .field-row:hover { background: var(--color-hover); }
  /* 行尾删除:静止中性灰且不显示 → 整行 hover 淡入 → 仅按钮自身 hover 转红。
     ⚠️ 2026-10-04：任务相关的行内删除已收口成 ActionMenu(⋮)（列表行/看板卡片/时间线），
     原先被引用的 BoardCard `.card-delete` 已删除。设置类页面这种「一行一个删除按钮」仍用本范式。 */
  .field-delete {
    flex: none; align-self: center;
    padding: 0; border: 0; background: transparent;
    color: var(--color-text-muted); font-size: 13px; cursor: pointer;
    opacity: 0; border-radius: var(--radius-sm);
    transition: opacity var(--transition-fast), color var(--transition-fast);
  }
  .field-row:hover .field-delete, .field-delete:focus-visible { opacity: 1; }
  .field-delete:hover { color: var(--color-danger); }
  .field-info { flex: 1; display: grid; gap: 4px; min-width: 0; }
  .field-primary { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .field-primary strong { font-weight: 500; }
  .field-key { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); background: var(--color-surface-sunken); padding: 1px 6px; border-radius: 4px; }
  /* 类型 / 必填胶囊:底色由令牌 color-mix 推导,浅色与暗色两套主题都成立 */
  .field-type { font-size: 11px; padding: 2px 7px; border-radius: 999px; font-weight: 500; }
  .type-text { background: color-mix(in srgb, var(--color-primary) 16%, transparent); color: var(--color-primary-strong); }
  .type-number { background: color-mix(in srgb, var(--type-design) 16%, transparent); color: var(--type-design); }
  .type-single_select { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .type-multi_select { background: color-mix(in srgb, var(--color-success) 16%, transparent); color: var(--color-success); }
  .badge.required { font-size: 11px; background: color-mix(in srgb, var(--color-danger) 16%, transparent); color: var(--color-danger); padding: 2px 7px; border-radius: 999px; font-weight: 500; }
  .field-options { display: flex; flex-wrap: wrap; gap: 4px; margin-top: 2px; }
  .opt-chip { padding: 1px 6px; background: var(--color-surface-sunken); border-radius: 4px; font-size: 11px; color: var(--color-text-muted); }

  /* 看板列列表:行式清单与自定义字段同款;操作组沿用「行 hover 淡入」范式 */
  .status-list { display: grid; }
  .status-row { display: flex; align-items: center; gap: 12px; padding: 8px 4px; border-bottom: 1px solid var(--color-border-weak); transition: background-color var(--transition-fast); }
  .status-row:last-child { border-bottom: 0; }
  .status-row:hover { background: var(--color-hover); }
  .status-info { flex: 1; display: flex; align-items: center; gap: 8px; min-width: 0; }
  .status-meta { font-size: 12px; color: var(--color-text-muted); }
  .badge.default { font-size: 11px; background: color-mix(in srgb, var(--color-primary) 16%, transparent); color: var(--color-primary-strong); padding: 2px 7px; border-radius: 999px; font-weight: 500; }
  .status-actions { flex: none; display: flex; align-items: center; gap: 2px; opacity: 0; transition: opacity var(--transition-fast); }
  .status-row:hover .status-actions, .status-actions:focus-within { opacity: 1; }
  .row-action {
    padding: 2px 6px; border: 0; background: transparent; border-radius: var(--radius-sm);
    color: var(--color-text-muted); font-size: 12px; cursor: pointer;
    transition: color var(--transition-fast), background-color var(--transition-fast);
  }
  .row-action:hover:not(:disabled) { color: var(--color-text); background: var(--color-hover); }
  .row-action:disabled { opacity: 0.35; cursor: default; }
  .row-action.danger:hover { color: var(--color-danger); background: transparent; }

  /* 弹窗表单:标签文字用 span 包 —— 与全站其余弹窗表单同一写法 */
  .form-stack label > span { color: var(--color-text-secondary); font-weight: 500; }
  .form-stack textarea { resize: vertical; }
  /* 复选框行:标签在右、控件在左,整行一行放下(压过全局 .form-stack label 的 grid) */
  .form-stack label.checkbox-label { display: flex; align-items: center; gap: 8px; color: var(--color-text-secondary); font-size: 13px; }
  .hint { color: var(--color-text-muted); font-size: 12px; }

  .danger-zone { border-color: color-mix(in srgb, var(--color-danger) 32%, var(--color-border)); }
  .danger-actions { display: flex; gap: 10px; }

  @media (max-width: 560px) {
    .danger-actions { display: grid; }
  }
</style>
