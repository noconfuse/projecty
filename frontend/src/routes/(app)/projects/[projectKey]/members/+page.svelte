<script lang="ts">
  import { page } from '$app/state';
  import { getOrgTree } from '$lib/api/departments';
  import {
    listDepartmentGrants,
    listProjectMembers,
    addProjectMember,
    updateProjectMember,
    revokeProjectMember,
    grantDepartment,
    revokeDepartmentGrant,
  } from '$lib/api/projects';
  import { activeMembers } from '$lib/features/task-permissions';
  import type { DepartmentView, MemberCandidate, ProjectDepartmentGrant, ProjectMember } from '$lib/api/types';
  import { onMount } from 'svelte';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import UserSearchSelect from '$lib/features/project-settings/UserSearchSelect.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Avatar from '$lib/components/Avatar.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';

  const projectKey = $derived(String(page.params.projectKey ?? ''));

  const ROLE_OPTIONS = [
    { value: 'manager', label: '负责人' },
    { value: 'member', label: '成员' },
    { value: 'viewer', label: '观察者' },
  ];

  // 角色强度:manager > member > viewer,与后端 authz 的 strongest 模型同口径。
  const ROLE_STRENGTH: Record<string, number> = { manager: 3, member: 2, viewer: 1 };
  const ROLE_LABEL: Record<string, string> = { manager: '负责人', member: '成员', viewer: '观察者' };
  function roleLabel(r: string): string {
    return ROLE_LABEL[r] ?? r;
  }
  // 生效角色 = 个人卡与部门卡取最强(只有 direct 行可能带 dept_role)。
  // 个人卡 viewer + 部门卡 member 时生效是 member——必须把这笔账显示出来,
  // 否则管理员以为「设了观察者」,对方实际一直是成员。
  function effectiveRole(member: ProjectMember): string {
    const dept = member.dept_role;
    if (dept && (ROLE_STRENGTH[dept] ?? 0) > (ROLE_STRENGTH[member.role] ?? 0)) return dept;
    return member.role;
  }

  let members = $state<ProjectMember[]>([]);
  let grants = $state<ProjectDepartmentGrant[]>([]);
  let departments = $state<DepartmentView[]>([]);
  let loading = $state(true);
  let saving = $state(false);

  // 权限:当前用户是否为该项目 manager 或超管。
  // ⚠️ 与 `projects/[projectKey]/settings/+page.svelte` 的 `canEdit` **同一套房规**。
  //    后端这一页的**五个写操作全是 `require_manager`**
  //    (`projects/service.rs` 的 add_member:543 / update_member:690 / revoke_member:724 /
  //     grant_department:780 / revoke_department_grant:823;读的 list_members:513 只要
  //     `require_visible`)。而本页此前**一处门禁都没有** ⇒ 只能看项目的人也会看到这些按钮,
  //    **点一次 403 一次**。
  const canManage = $derived.by(() => {
    if (meStore.isAdmin) return true;
    const meId = meStore.current?.id;
    if (!meId) return false;
    return members.some((m) => m.user_id === meId && m.role === 'manager' && !m.revoked_at);
  });

  let memberModalOpen = $state(false);
  let selectedCandidate = $state<MemberCandidate | null>(null);
  let role = $state<'manager' | 'member' | 'viewer'>('member');
  // Dropdown 的 onselect 回调给的是 string;收口到这里断言一次,免得在模板里撒 as。
  function pickRole(value: string) {
    role = value as 'manager' | 'member' | 'viewer';
  }

  let grantModalOpen = $state(false);
  let departmentId = $state('');
  let grantRole = $state<'member' | 'viewer'>('member');
  // Dropdown 的 onselect 回调给的是 string;收口到这里断言一次,免得在模板里撒 as。
  function pickGrantRole(value: string) {
    grantRole = value as 'member' | 'viewer';
  }

  // 成员/授权接口保留已撤销行(revoked_at 非空,供审计),页面只展示生效中的。
  // ⚠️ 成员那半用共用出口 `activeMembers()` —— 2026-10-09 全仓查过，手写过滤的地方漏了四处。
  const liveMembers = $derived(activeMembers(members));
  let activeGrants = $derived(grants.filter((g) => !g.revoked_at));

  async function load() {
    loading = true;
    try {
      const [m, g, d] = await Promise.all([
        listProjectMembers(projectKey),
        listDepartmentGrants(projectKey),
        // ⚠️ 部门取 **`org-tree`（全公司）**，不是 `listDepartments()`。后者对非超管只有
        //    「我所属部门 + 它的下级」⇒ 项目被授权给**我的上级部门**时这里查不到名字,
        //    界面就把那串 UUID 打出来了（用户 2026-10-08 报）。`org-tree` 只返回活跃部门。
        //    ⚠️ 连带效果：下面「添加部门授权」的下拉也随之列出**全公司**部门（后端本来就允许
        //       —— `grant_department` 只要求 manager、不限部门）。
        getOrgTree(),
      ]);
      members = m.data.items;
      grants = g.data.items;
      departments = d.data.departments;
    } catch (e) {
      toastErr(e, '成员数据加载失败');
    } finally {
      loading = false;
    }
  }
  onMount(load);

  function openMemberModal() {
    if (!canManage) return;
    selectedCandidate = null;
    role = 'member';
    memberModalOpen = true;
  }

  async function addMember(event: SubmitEvent) {
    event.preventDefault();
    if (!selectedCandidate) return;
    saving = true;
    try {
      members = (await addProjectMember(projectKey, { user_id: selectedCandidate.user_id, role })).data.items;
      memberModalOpen = false;
      toast.success('已添加成员');
    } catch (e) {
      toastErr(e, '添加成员失败');
    } finally {
      saving = false;
    }
  }

  async function changeRole(member: ProjectMember, value: string) {
    if (!canManage) return;
    const role = value as ProjectMember['role'];
    if (role === member.role) return;
    try {
      members = (await updateProjectMember(projectKey, member.user_id, role)).data.items;
    } catch (e) {
      toastErr(e, '修改角色失败');
    }
  }

  async function revoke(member: ProjectMember) {
    if (!canManage) return;
    if (!(await confirmDialog({ title: '撤销成员', message: `确定撤销 ${member.display_name} 的项目成员资格吗？`, confirmLabel: '撤销', danger: true }))) return;
    try {
      members = (await revokeProjectMember(projectKey, member.user_id)).data.items;
    } catch (e) {
      toastErr(e, '撤销失败');
    }
  }

  function openGrantModal() {
    if (!canManage) return;
    departmentId = '';
    grantRole = 'member';
    grantModalOpen = true;
  }

  async function addGrant(event: SubmitEvent) {
    event.preventDefault();
    if (!departmentId) return;
    saving = true;
    try {
      grants = (await grantDepartment(projectKey, departmentId, grantRole)).data.items;
      grantModalOpen = false;
      toast.success('已添加部门授权');
    } catch (e) {
      toastErr(e, '授权失败');
    } finally {
      saving = false;
    }
  }

  async function revokeGrant(id: string) {
    if (!canManage) return;
    if (!(await confirmDialog({ title: '撤销部门授权', message: '确定撤销该部门授权吗？', confirmLabel: '撤销', danger: true }))) return;
    try {
      grants = (await revokeDepartmentGrant(projectKey, id)).data.items;
    } catch (e) {
      toastErr(e, '撤销授权失败');
    }
  }
</script>

<div class="members-page">
  <!-- 页头与任务/文档页同款紧凑结构:左 meta 右操作,一级 tab 已承担页面标识 -->
  <header class="page-head">
    <div class="meta-row">
      {#if !loading}
        <span class="meta-item">{liveMembers.length} 位成员</span><span class="sep">·</span>
        <span class="meta-item">{activeGrants.length} 项部门授权</span>
      {/if}
    </div>
    {#if canManage}
      <div class="header-actions">
        <button class="btn btn-primary btn-sm" type="button" onclick={openMemberModal}>＋ 添加成员</button>
      </div>
    {/if}
  </header>

  {#if loading}
    <LoadingState label="正在加载权限配置…" />
  {:else}
    <div class="sections">
      <section>
        <h2 class="section-label">项目成员</h2>
        {#if liveMembers.length === 0}
          <EmptyState title="还没有成员" actionLabel={canManage ? '添加第一位成员' : undefined} onAction={openMemberModal} />
        {:else}
          <!-- Notion 风格行式列表:细分隔线 + hover 整行浅灰,撤销按钮 hover 淡入 -->
          <div class="row-list">
            {#each liveMembers as member (member.user_id)}
              {@const effective = effectiveRole(member)}
              <div class="member-row">
                <Avatar name={member.display_name} size={28} />
                <div class="row-main">
                  <span class="row-title">{member.display_name}</span>
                  <span class="row-sub">{member.source === 'department' ? `${member.account} · 来自部门 ${member.department_name ?? ''}` : effective !== member.role ? `${member.account} · 部门「${member.dept_department_name}」授权${roleLabel(effective)}` : member.account}</span>
                </div>
                <!-- 右侧固定宽度操作槽:角色胶囊 + 撤销图标,保证所有行落在同一条右基线 -->
                <div class="row-actions">
                  {#if member.source === 'department'}
                    <span class="dept-badge" title="由部门授权带入，需在下方「部门授权」中调整">{member.role === 'member' ? '成员' : '观察者'}</span>
                    <!-- 该行无撤销操作,留出等宽占位,避免角色胶囊被顶到最右而与上方行错位 -->
                    <span class="row-spacer" aria-hidden="true"></span>
                  {:else}
                    <!-- 个人卡角色低于部门卡时,生效的是部门卡——亮出来,免得「设了观察者」成为显示谎言 -->
                    {#if effective !== member.role}
                      <span class="dept-badge warn" title="个人卡是「{roleLabel(member.role)}」，部门「{member.dept_department_name}」另有「{roleLabel(effective)}」授权，按最强生效">生效：{roleLabel(effective)}</span>
                    {/if}
                    {#if canManage}
                      <!-- 角色胶囊:常驻细描边表示可点击,展开面板右对齐 -->
                      <Dropdown class="compact" value={member.role} options={ROLE_OPTIONS} ariaLabel="调整角色" align="right" onselect={(value) => changeRole(member, value)} />
                      <button class="btn btn-sm icon-btn row-action" type="button" title="撤销成员" onclick={() => revoke(member)}>
                        <Icon name="trash" size={13} />
                      </button>
                    {/if}
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </section>

      <section>
        <!-- 区头与页头同构:左标签右主按钮,和「添加成员」保持一致 -->
        <div class="section-head">
          <h2 class="section-label">部门授权<span class="section-hint">授权沿部门层级向下生效</span></h2>
          {#if canManage}
            <button class="btn btn-primary btn-sm" type="button" onclick={openGrantModal}>＋ 添加部门授权</button>
          {/if}
        </div>
        {#if activeGrants.length > 0}
          <div class="row-list">
            {#each activeGrants as grant (grant.department_id)}
              {@const department = departments.find((d) => d.id === grant.department_id)}
              <div class="member-row">
                <span class="row-icon"><Icon name="users" size={15} /></span>
                <div class="row-main">
                  <!-- ⚠️ 兜底**不能**是 `grant.department_id` —— 那会把 UUID 直接打在界面上。
                       改用 `org-tree` 后,查不到只剩「部门已被删除」这一种情况。 -->
                  <span class="row-title">{department?.name || '已删除的部门'}</span>
                  <span class="row-sub"><code class="row-code">{department?.code ?? '—'}</code></span>
                </div>
                <div class="row-actions">
                  <span class="dept-badge" title="部门授权的角色，需重新授权才能调整">{grant.role === 'member' ? '成员' : '观察者'}</span>
                  {#if canManage}
                    <button class="btn btn-sm icon-btn row-action" type="button" title="撤销授权" onclick={() => revokeGrant(grant.department_id)}>
                      <Icon name="trash" size={13} />
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        {:else}
          <EmptyState title="还没有部门授权" size="sm" />
        {/if}
      </section>
    </div>
  {/if}

  <Modal open={memberModalOpen} title="添加成员" width={440} onClose={() => (memberModalOpen = false)}>
    <form id="add-member-form" class="form-stack" onsubmit={addMember}>
      <label>
        <span>成员</span>
        <UserSearchSelect {projectKey} selected={selectedCandidate} onselect={(candidate) => (selectedCandidate = candidate)} />
      </label>
      <label>
        <span>角色</span>
        <Dropdown
          value={role}
          options={[
            { value: 'manager', label: '负责人' },
            { value: 'member', label: '成员' },
            { value: 'viewer', label: '观察者' }
          ]}
          ariaLabel="角色"
          class="boxed"
          onselect={pickRole}
        />
      </label>
    </form>
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (memberModalOpen = false)}>取消</button>
      <button class="btn btn-primary" type="submit" form="add-member-form" disabled={saving || !selectedCandidate}>
        {saving ? '添加中…' : '添加成员'}
      </button>
    {/snippet}
  </Modal>

  <Modal open={grantModalOpen} title="添加部门授权" width={440} onClose={() => (grantModalOpen = false)}>
    <form id="add-grant-form" class="form-stack" onsubmit={addGrant}>
      <label>
        <span>部门</span>
        <Dropdown
          value={departmentId}
          options={[
            { value: '', label: '请选择部门' },
            ...departments.map((department) => ({ value: department.id, label: `${department.name} · ${department.code}` }))
          ]}
          ariaLabel="部门"
          class="boxed"
          onselect={(value) => (departmentId = value)}
        />
      </label>
      <label>
        <span>授权角色</span>
        <Dropdown
          value={grantRole}
          options={[
            { value: 'member', label: '成员' },
            { value: 'viewer', label: '观察者' }
          ]}
          ariaLabel="授权角色"
          class="boxed"
          onselect={pickGrantRole}
        />
      </label>
    </form>
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (grantModalOpen = false)}>取消</button>
      <button class="btn btn-primary" type="submit" form="add-grant-form" disabled={saving || !departmentId}>
        {saving ? '添加中…' : '添加授权'}
      </button>
    {/snippet}
  </Modal>
</div>

<style>
  /* 页头间距由 .page-head margin-bottom 提供,与任务/文档页一致 */
  .members-page { display: grid; }
  .sections { display: grid; gap: 26px; }

  .section-label { display: flex; align-items: baseline; gap: 8px; margin: 0 0 4px; font-size: 12px; font-weight: 500; letter-spacing: 0.04em; color: var(--color-text-muted); }
  .section-hint { font-weight: 400; letter-spacing: 0; }
  .section-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin: 0 0 4px; }
  .section-head .section-label { margin: 0; }

  .row-list { display: grid; }
  .member-row { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-bottom: 1px solid var(--color-border-weak); border-radius: var(--radius-md); transition: background var(--transition-fast); }
  .member-row:hover { background: var(--color-hover); }
  .row-main { display: grid; gap: 1px; min-width: 0; flex: 1; }
  .row-title { font-size: 13px; font-weight: 500; color: var(--color-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row-sub { font-size: 12px; color: var(--color-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row-icon { flex: none; display: inline-flex; align-items: center; justify-content: center; width: 28px; height: 28px; color: var(--color-text-muted); }

  /* 右侧操作槽:固定最小宽度 + 右对齐,角色胶囊与撤销图标在所有行落在同一基线 */
  .row-actions { flex: none; display: flex; align-items: center; justify-content: flex-end; gap: 4px; min-width: 100px; }
  /* 无操作行(部门带入的成员)留出与图标按钮等宽的占位 */
  .row-spacer { flex: none; width: 24px; height: 24px; }

  /* 只读角色徽章:与 Dropdown.compact 触发框同高同圆角,仅靠弱化字色 + 无箭头区分「不可点」 */
  .dept-badge { flex: none; display: inline-flex; align-items: center; height: 24px; padding: 0 8px; border: 1px solid var(--color-border); border-radius: var(--radius-sm); color: var(--color-text-muted); font-size: 12px; white-space: nowrap; cursor: default; }
  /* 生效角色高于个人卡角色时的警示变体:不是错误,但必须显眼——这是笔容易被看漏的账 */
  .dept-badge.warn { border-color: color-mix(in srgb, var(--color-warning) 55%, transparent); background: color-mix(in srgb, var(--color-warning) 12%, transparent); color: var(--color-warning); font-weight: 500; }

  /* 部门编码:与部门列表页 .dept-code 同一语言 */
  .row-code { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }

  /* 撤销图标:静止为中性灰,仅自身 hover 才转危险色,避免整行 hover 时跳出一块红 */
  .row-action { flex: none; color: var(--color-text-muted); opacity: 0; transition: opacity var(--transition-fast), background-color var(--transition-fast), color var(--transition-fast); }
  .member-row:hover .row-action, .row-action:focus-visible { opacity: 1; }
  .row-action:hover { color: var(--color-danger); background: color-mix(in srgb, var(--color-danger) 10%, transparent); }

  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
</style>
