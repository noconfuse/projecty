<script lang="ts">
  import { page } from '$app/state';
  import {
    createDepartment,
    deleteDepartment,
    listDepartmentMembers,
    getOrgTree,
    listDepartmentProjects,
    updateDepartment
  } from '$lib/api/departments';
  import type { DepartmentMember, DepartmentView, ProjectView } from '$lib/api/types';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import InviteModal from '$lib/components/InviteModal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';

  const id = $derived(String(page.params.departmentId ?? ''));

  let all = $state<DepartmentView[]>([]);
  let members = $state<DepartmentMember[]>([]);
  let projects = $state<ProjectView[]>([]);
  let loading = $state(true);
  let tab = $state<'members' | 'projects'>('members');
  /** 非空 = 关联项目没取到。非超管看别人部门时后端会 403 —— 那是**预期**，不该让整页失败。 */
  let projectsError = $state<string | null>(null);

  // 管理操作仅对超管可见,服务端仍以 require_admin 兜底。
  const isAdmin = $derived(meStore.isAdmin);

  // 生成邀请链接：超管可邀任意部门，普通成员只能邀自己所属的部门，与后端 create_invite 同口径。
  const canInvite = $derived(isAdmin || members.some((member) => member.user_id === meStore.current?.id));

  const department = $derived(all.find((item) => item.id === id) ?? null);
  const parent = $derived(department?.parent_id ? all.find((item) => item.id === department.parent_id) ?? null : null);
  const children = $derived(
    all
      .filter((item) => item.parent_id === id)
      .sort((left, right) => left.sort_order - right.sort_order || left.name.localeCompare(right.name))
  );

  // 部门信息编辑(名称/编码/排序)
  let editing = $state(false);
  let editName = $state('');
  let editCode = $state('');
  let editSort = $state('0');
  let savingEdit = $state(false);

  // 新增下级部门
  let showChildForm = $state(false);
  let childName = $state('');
  let childCode = $state('');
  let childSort = $state('0');
  let savingChild = $state(false);

  let busyChildId = $state<string | null>(null);
  let inviteOpen = $state(false);

  async function load() {
    loading = true;
    projectsError = null;
    try {
      // ⚠️ 部门树用 `org-tree`（**全公司**）：这个页面在侧栏对所有人可见，是「组织架构」页。
      //    原来的 `listDepartments()` 对非超管只有自己那棵子树 ⇒ 点进别的部门会「部门不存在」。
      const [treeResponse, memberResponse] = await Promise.all([getOrgTree(), listDepartmentMembers(id)]);
      all = treeResponse.data.departments;
      members = memberResponse.data.items;
      editing = false;
      showChildForm = false;
    } catch (error) {
      toastErr(error, '部门详情加载失败');
      loading = false;
      return;
    }
    // 关联项目**单独取**：项目有自己的一套权限，非超管看别的部门会 403 —— 那是预期。
    // ⚠️ 别并进上面的 `Promise.all`，否则一个 403 会把整页拖成「加载失败」。
    try {
      projects = (await listDepartmentProjects(id)).data.items;
    } catch {
      projects = [];
      projectsError = '无权查看该部门的关联项目';
    }
    loading = false;
  }

  function startEdit() {
    if (!department) return;
    editName = department.name;
    editCode = department.code;
    editSort = String(department.sort_order);
    editing = true;
  }

  function openChildForm() {
    childName = '';
    childCode = '';
    childSort = '0';
    showChildForm = true;
  }

  async function saveEdit(event: SubmitEvent) {
    event.preventDefault();
    if (!editName.trim() || !editCode.trim()) {
      toast.error('部门名称与部门编码不能为空');
      return;
    }
    savingEdit = true;
    try {
      const updated = (
        await updateDepartment(id, {
          name: editName.trim(),
          code: editCode.trim(),
          sort_order: Number(editSort) || 0
        })
      ).data;
      all = all.map((item) => (item.id === updated.id ? updated : item));
      editing = false;
    } catch (error) {
      toastErr(error, '部门信息保存失败');
    } finally {
      savingEdit = false;
    }
  }

  async function addChild(event: SubmitEvent) {
    event.preventDefault();
    if (!childName.trim() || !childCode.trim()) {
      toast.error('下级部门名称与编码不能为空');
      return;
    }
    savingChild = true;
    try {
      const created = (
        await createDepartment({
          parent_id: id,
          name: childName.trim(),
          code: childCode.trim(),
          sort_order: Number(childSort) || 0
        })
      ).data;
      all = [...all, created];
      childName = '';
      childCode = '';
      childSort = '0';
      showChildForm = false;
    } catch (error) {
      toastErr(error, '新增下级部门失败');
    } finally {
      savingChild = false;
    }
  }

  async function renameChild(child: DepartmentView) {
    const value = await promptDialog({ title: '重命名下级部门', label: '部门名称', initial: child.name });
    if (!value?.trim() || value.trim() === child.name) return;
    busyChildId = child.id;
    try {
      const updated = (await updateDepartment(child.id, { name: value.trim() })).data;
      all = all.map((item) => (item.id === updated.id ? updated : item));
    } catch (error) {
      toastErr(error, '修改下级部门失败');
    } finally {
      busyChildId = null;
    }
  }

  async function removeChild(child: DepartmentView) {
    if (
      !(await confirmDialog({
        title: '删除下级部门',
        message: `确定删除部门“${child.name}”吗？仍含下级或关联项目时会被拒绝。`,
        confirmLabel: '删除',
        danger: true
      }))
    ) {
      return;
    }
    busyChildId = child.id;
    try {
      await deleteDepartment(child.id);
      all = all.filter((item) => item.id !== child.id);
    } catch (error) {
      toastErr(error, '删除下级部门失败');
    } finally {
      busyChildId = null;
    }
  }

  const roleName = (role: string) => (role === 'super_admin' ? '超级管理员' : '成员');
  const formatDate = (value: string) =>
    new Date(value).toLocaleDateString('zh-CN', { year: 'numeric', month: 'numeric', day: 'numeric' });

  bindReload(() => void load());
</script>

{#if loading}
  <LoadingState label="正在加载部门详情…" />
{:else if department}
  <nav class="breadcrumbs" aria-label="面包屑">
    <a href="/departments">部门</a>
    {#if parent}<span>/</span><a href={`/departments/${parent.id}`}>{parent.name}</a>{/if}
    <span>/</span><strong>{department.name}</strong>
  </nav>

  <div class="toolbar">
    <span class="page-title">
      <code class="dept-code">{department.code}</code>
      <span>{department.name}</span>
    </span>
    <div class="toolbar-actions">
      {#if isAdmin}
        <button class="btn btn-secondary btn-sm" type="button" onclick={startEdit}>编辑</button>
      {/if}
      {#if canInvite}
        <button class="btn btn-primary btn-sm" type="button" onclick={() => (inviteOpen = true)}>
          <Icon name="link" size={14} /> 邀请加入
        </button>
      {/if}
    </div>
  </div>

  <dl class="info-list">
    <div><dt>部门编码</dt><dd><code>{department.code}</code></dd></div>
    <div><dt>上级部门</dt><dd>{parent ? parent.name : '顶级部门'}</dd></div>
    <div><dt>下级部门</dt><dd>{children.length} 个</dd></div>
    <div><dt>部门员工</dt><dd>{members.length} 人</dd></div>
    <div><dt>创建时间</dt><dd>{formatDate(department.created_at)}</dd></div>
  </dl>

  <div class="child-section">
    <div class="toolbar">
      <span class="subsection-title">下级部门</span>
      {#if isAdmin}
        <button class="btn btn-secondary btn-sm" type="button" onclick={openChildForm}>＋ 新增下级</button>
      {/if}
    </div>

    <div class="child-list">
      {#each children as child (child.id)}
        <div class="child-row">
          <a href={`/departments/${child.id}`}>
            <strong>{child.name}</strong>
            <code>{child.code}</code>
          </a>
          {#if isAdmin}
            <span class="child-actions">
              <button class="btn btn-sm btn-muted" type="button" disabled={busyChildId === child.id} onclick={() => renameChild(child)}>编辑</button>
              <button class="btn btn-sm btn-danger" type="button" disabled={busyChildId === child.id} onclick={() => removeChild(child)}>删除</button>
            </span>
          {/if}
        </div>
      {:else}
        <EmptyState title="没有下级部门" size="sm" />
      {/each}
    </div>
  </div>

  <nav class="detail-tabs" aria-label="部门数据导航">
    <button type="button" class:active={tab === 'members'} aria-current={tab === 'members' ? 'page' : undefined} onclick={() => (tab = 'members')}>
      员工 <small>{members.length}</small>
    </button>
    <button type="button" class:active={tab === 'projects'} aria-current={tab === 'projects' ? 'page' : undefined} onclick={() => (tab = 'projects')}>
      关联项目 <small>{projects.length}</small>
    </button>
  </nav>

  {#if tab === 'members'}
    {#if members.length}
      <div class="table-wrap">
        <table class="data-table">
          <thead>
            <tr><th>姓名</th><th>账号</th><th>系统角色</th><th>状态</th><th>加入时间</th></tr>
          </thead>
          <tbody>
            {#each members as member (member.user_id)}
              <tr>
                <td class="cell-strong">{member.display_name}</td>
                <td>{member.account}</td>
                <td>{roleName(member.system_role)}</td>
                <td><span class:offline={!member.is_active}>{member.is_active ? '在职' : '已停用'}</span></td>
                <td>{formatDate(member.joined_at)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <EmptyState title="还没有员工加入该部门" size="sm" />
    {/if}
  {:else}
    <div class="project-list">
      {#each projects as project (project.id)}
        <a href={`/projects/${project.project_key}`}>
          <strong>{project.project_key} · {project.name}</strong>
          <span>{project.description || '暂无描述'}</span>
        </a>
      {:else}
        <EmptyState title={projectsError ?? '没有可见的关联项目'} size="sm" />
      {/each}
    </div>
  {/if}
{:else}
  <p class="state-box">部门不存在</p>
{/if}

<Modal open={editing} title="编辑部门信息" width={460} onClose={() => (editing = false)}>
  <form id="department-edit-form" class="form-stack" onsubmit={saveEdit}>
    <label>
      <span>部门名称</span>
      <input class="field" bind:value={editName} placeholder="例如 研发中心" />
    </label>
    <label>
      <span>部门编码</span>
      <input class="field" bind:value={editCode} placeholder="例如 RD" />
    </label>
    <label>
      <span>排序</span>
      <input class="field" type="number" bind:value={editSort} />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (editing = false)} disabled={savingEdit}>取消</button>
    <button class="btn btn-primary" type="submit" form="department-edit-form" disabled={savingEdit}>{savingEdit ? '保存中…' : '保存'}</button>
  {/snippet}
</Modal>

<Modal open={showChildForm} title="新增下级部门" width={460} onClose={() => (showChildForm = false)}>
  <form id="department-child-form" class="form-stack" onsubmit={addChild}>
    <label>
      <span>部门名称</span>
      <input class="field" bind:value={childName} placeholder="例如 前端组" />
    </label>
    <label>
      <span>部门编码</span>
      <input class="field" bind:value={childCode} placeholder="例如 FE" />
    </label>
    <label>
      <span>排序</span>
      <input class="field" type="number" bind:value={childSort} />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (showChildForm = false)} disabled={savingChild}>取消</button>
    <button class="btn btn-primary" type="submit" form="department-child-form" disabled={savingChild}>{savingChild ? '创建中…' : '创建'}</button>
  {/snippet}
</Modal>

<InviteModal open={inviteOpen} onClose={() => (inviteOpen = false)} departmentId={id} />

<style>
  .breadcrumbs { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--color-text-muted); margin-bottom: 8px; }
  .breadcrumbs a { color: var(--color-text-muted); text-decoration: none; }
  .breadcrumbs a:hover { color: var(--color-primary-strong); }
  .breadcrumbs strong { color: var(--color-text); font-weight: 500; }

  .toolbar { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin: 4px 0 14px; }
  .toolbar-actions { display: flex; gap: 8px; }
  .page-title { display: flex; align-items: center; gap: 10px; font-size: 18px; font-weight: 600; }
  .dept-code { font-family: var(--font-mono); font-size: 13px; color: var(--color-text-muted); font-weight: 400; }

  .info-list { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 10px; margin: 0 0 18px; }
  .info-list div { display: grid; gap: 4px; padding: 10px 12px; background: var(--color-surface-sunken); border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); }
  .info-list dt { color: var(--color-text-muted); font-size: 12px; }
  .info-list dd { margin: 0; font-size: 13px; font-weight: 500; }
  .info-list code { font-family: var(--font-mono); font-size: 12px; }

  /* 弹窗表单:标签文字用 span 包 —— 与全站其余弹窗表单同一写法 */
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }

  .child-section { margin-bottom: 18px; }
  .subsection-title { font-weight: 500; font-size: 14px; color: var(--color-text); }

  .child-list { display: grid; gap: 6px; margin-bottom: 14px; }
  .child-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 12px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); background: var(--color-surface-sunken); }
  .child-row a { display: flex; align-items: baseline; gap: 8px; text-decoration: none; color: var(--color-text); }
  .child-row a:hover strong { color: var(--color-primary-strong); }
  .child-row a code { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }
  .child-actions { display: flex; gap: 4px; }
  .child-actions button:disabled { cursor: not-allowed; opacity: 0.45; }

  .detail-tabs { display: flex; gap: 2px; margin: 14px 0 0; border-bottom: 1px solid var(--color-border); }
  .detail-tabs button { padding: 8px 10px; margin-bottom: -1px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--color-text-muted); font-size: 13px; cursor: pointer; transition: color var(--transition-fast), border-color var(--transition-fast); }
  .detail-tabs button:hover { color: var(--color-text); }
  .detail-tabs button.active { color: var(--color-text); border-bottom-color: var(--color-primary); }
  .detail-tabs small { margin-left: 4px; font-size: 11px; }

  .table-wrap { overflow-x: auto; margin-top: 10px; }
  .table-wrap table { min-width: 560px; width: 100%; border-collapse: collapse; font-size: 13px; }
  .table-wrap th { text-align: left; padding: 8px 10px; color: var(--color-text-muted); font-size: 12px; border-bottom: 1px solid var(--color-border); font-weight: 500; }
  .table-wrap td { padding: 10px; border-bottom: 1px solid var(--color-border-weak); }
  .cell-strong { color: var(--color-text); font-weight: 500; }
  .offline { color: var(--color-danger); }

  .project-list { display: grid; gap: 6px; margin-top: 10px; }
  .project-list a { display: grid; gap: 4px; padding: 11px 12px; border-radius: var(--radius-md); border: 1px solid var(--color-border-weak); background: var(--color-surface-sunken); text-decoration: none; color: var(--color-text); }
  .project-list a:hover strong { color: var(--color-primary-strong); }
  .project-list span { color: var(--color-text-muted); font-size: 13px; }

  .state-box { text-align: center; color: var(--color-text-muted); padding: 32px 0; }
</style>
