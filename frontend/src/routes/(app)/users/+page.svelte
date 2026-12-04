<script lang="ts">
  import { onMount } from 'svelte';
  import { listDepartments } from '$lib/api/departments';
  import { me } from '$lib/api/auth';
  import { createUser, deleteUser, downloadUserTemplate, importUsers, listUsers, updateUser, type UserListQuery } from '$lib/api/users';
  import Modal from '$lib/components/Modal.svelte';
  import DepartmentGroupSelect from '$lib/features/user-form/DepartmentGroupSelect.svelte';
  import { alertDialog, confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import type { DepartmentView, MeResponse, UserImportReport, UserView } from '$lib/api/types';

  let credCopyState = $state<'idle' | 'ok' | 'fail'>('idle');
  let credCopyTimer: ReturnType<typeof setTimeout> | undefined;
  let currentUser = $state<MeResponse | null>(null);
  let users = $state<UserView[]>([]);
  let departments = $state<DepartmentView[]>([]);
  let loading = $state(true);
  // —— 分页 ——
  // 后端 list_users 一直是分页的(page_size 默认 30、上限 100),但这个页面以前**不传 page**,
  // 于是「第 1 页 30 条」被当成了全部:员工超过 30 人时列表静默截断,
  // 页头「共 N 个用户」报的也只是本页条数 —— 数字和事实都对不上。
  // 现在按「审计」列表同一套约定翻页(上一页 / 下一页),总数走后端返回的 total。
  const PAGE_SIZE = 50;
  let page = $state(1);
  let total = $state(0);
  let hasMore = $state(false);
  let search = $state('');
  let departmentFilter = $state('');
  let includeInactive = $state(false);
  let account = $state('');
  let displayName = $state('');
  let password = $state('');
  let role = $state<'user' | 'super_admin'>('user');
  // Dropdown 的 onselect 回调给的是 string;收口到这里断言一次,免得在模板里撒 as。
  function pickRole(value: string) {
    role = value as 'user' | 'super_admin';
  }
  let selectedDepartments = $state<string[]>([]);
  let saving = $state(false);
  let createOpen = $state(false);
  // 创建成功后的凭据卡片:初始密码只在此时可知,给「一键复制」转交给同事
  let createdCredentials = $state<{ account: string; displayName: string; password: string } | null>(null);
  // 行内「部门」编辑弹窗:下拉多选,保存时整体替换归属
  let deptEditUser = $state<UserView | null>(null);
  let deptEditIds = $state<string[]>([]);
  let savingDepartments = $state(false);
  let importFile = $state<File | null>(null);
  let importing = $state(false);
  let importReport = $state<UserImportReport | null>(null);
  let importInput = $state<HTMLInputElement | null>(null);

  const roleLabel = (value: string) => (value === 'super_admin' ? '超级管理员' : '员工');

  // 有没有生效的筛选:决定「重置」是否可点(与任务页同一套约定)。
  const hasFilters = $derived(Boolean(search.trim() || departmentFilter || includeInactive));

  function resetFilters() {
    search = '';
    departmentFilter = '';
    includeInactive = false;
    void load(1);
  }

  // ⚠️ 任何筛选条件变化都必须回到第 1 页 —— 否则「在第 3 页把搜索词换掉」会去请求
  //    第 3 页的新结果集,前两页的命中项直接被跳过(用户看到的就是「搜出来的东西少了」)。
  //    所以下面所有筛选入口一律 `void load(1)`。
  async function load(targetPage = 1) {
    const query: UserListQuery = { page: targetPage, page_size: PAGE_SIZE };
    if (search.trim()) query.search = search.trim();
    if (departmentFilter) query.department_id = departmentFilter;
    if (includeInactive) query.include_inactive = true;
    try {
      const resp = (await listUsers(query)).data;
      users = resp.items;
      page = resp.page;
      total = resp.total;
      hasMore = resp.has_more;
    } catch (error) {
      toastErr(error, '用户加载失败');
    }
  }

  onMount(async () => {
    try {
      currentUser = (await me()).data;
      if (currentUser.system_role !== 'super_admin') return;
      departments = (await listDepartments()).data.items;
      await load(1);
      // 从开局清单等入口带 ?create=1 进来时直接打开创建弹窗(清掉参数避免刷新重开)
      const params = new URLSearchParams(window.location.search);
      if (params.get('create') === '1') {
        openCreate();
        window.history.replaceState(null, '', '/users');
      }
    } catch (error) {
      toastErr(error, '页面初始化失败');
    } finally {
      loading = false;
    }
  });

  function openCreate() {
    account = ''; displayName = ''; password = ''; role = 'user'; selectedDepartments = [];
    createOpen = true;
  }

  async function submitCreate(event: SubmitEvent) {
    event.preventDefault();
    const missing = [
      !account.trim() && '登录账号',
      !displayName.trim() && '姓名',
      !password && '初始密码'
    ].filter((x): x is string => Boolean(x));
    if (missing.length) {
      toast.error(`请先填写：${missing.join('、')}`);
      return;
    }
    saving = true;
    try {
      await createUser({ account: account.trim(), password, display_name: displayName.trim(), system_role: role, department_ids: selectedDepartments });
      // 新建后回第 1 页重拉,而不是往当前页插一行:列表按 created_at 倒序,新用户属于第 1 页;
      // 若当时正停在第 3 页,直接插进去会出现在错误的位置,总数也对不上。
      createOpen = false;
      await load(1);
      createdCredentials = { account: account.trim(), displayName: displayName.trim(), password };
    } catch (error) {
      toastErr(error, '新增用户失败');
    } finally {
      saving = false;
    }
  }

  async function copyCredentials() {
    if (!createdCredentials) return;
    const text = [
      '朴捷系统账号已开通',
      `登录地址：${window.location.origin}/login`,
      `账号：${createdCredentials.account}`,
      `姓名：${createdCredentials.displayName}`,
      `初始密码：${createdCredentials.password}`,
      '（首次登录会要求修改密码）',
    ].join('\n');
    credCopyState = (await copyText(text)) ? 'ok' : 'fail';
    clearTimeout(credCopyTimer);
    credCopyTimer = setTimeout(() => (credCopyState = 'idle'), 1600);
  }

  async function rename(user: UserView) {
    const value = await promptDialog({ title: '修改姓名', label: '姓名', initial: user.display_name });
    if (!value?.trim() || value.trim() === user.display_name) return;
    try {
      const updated = (await updateUser(user.id, { display_name: value.trim() })).data;
      users = users.map((item) => (item.id === user.id ? { ...item, ...updated } : item));
    } catch (error) {
      toastErr(error, '修改姓名失败');
    }
  }

  async function resetPassword(user: UserView) {
    const value = await promptDialog({ title: '重置密码', label: `为「${user.display_name}」设置新密码(8-128 位)`, placeholder: '新密码' });
    if (!value) return;
    try {
      await updateUser(user.id, { password: value });
      await alertDialog({ title: '密码已重置', message: '该账号的所有登录会话已失效。' });
    } catch (error) {
      toastErr(error, '重置密码失败');
    }
  }

  function changeDepartments(user: UserView) {
    deptEditIds = user.departments.map((item) => item.id);
    deptEditUser = user;
  }

  async function saveDepartments() {
    if (!deptEditUser) return;
    savingDepartments = true;
    try {
      const updated = (await updateUser(deptEditUser.id, { department_ids: deptEditIds })).data;
      users = users.map((item) => (item.id === updated.id ? { ...item, ...updated } : item));
      deptEditUser = null;
    } catch (error) {
      toastErr(error, '调整部门失败');
    } finally {
      savingDepartments = false;
    }
  }

  async function toggleActive(user: UserView) {
    const action = user.is_active ? '停用' : '启用';
    if (!(await confirmDialog({ title: `${action}账号`, message: `确定${action}「${user.display_name}」吗？`, confirmLabel: action, danger: user.is_active }))) return;
    try {
      const updated = (await updateUser(user.id, { is_active: !user.is_active })).data;
      if (!includeInactive && !updated.is_active) {
        users = users.filter((item) => item.id !== user.id);
        total = Math.max(0, total - 1);
        // 本页被删空就退一页 —— 否则会停在一个 0 行的空白页上,而后面明明还有数据。
        if (users.length === 0 && page > 1) void load(page - 1);
      } else {
        users = users.map((item) => (item.id === user.id ? { ...item, ...updated } : item));
      }
    } catch (error) {
      toastErr(error, `${action}失败`);
    }
  }

  // 删除账号：后端是**软删**，所以这里跟 toggleActive 一样只是「从当前页摘掉 + 总数减一」，
  // 不做任何本地「真删」的假象。⚠️ 不能删自己，后端会回 409，落到 toastErr 里说清楚。
  async function removeUser(user: UserView) {
    if (
      !(await confirmDialog({
        title: '删除账号',
        message: `确定删除「${user.display_name}」（${user.account}）吗？删除后该账号不能再登录，历史记录会保留。`,
        confirmLabel: '删除',
        danger: true
      }))
    )
      return;
    try {
      await deleteUser(user.id);
      users = users.filter((item) => item.id !== user.id);
      total = Math.max(0, total - 1);
      // 本页被删空就退一页 —— 否则会停在一个 0 行的空白页上,而后面明明还有数据。
      if (users.length === 0 && page > 1) void load(page - 1);
      // ⚠️ `toast` 是个**对象**（`toast.error/success/info`），不是函数 —— 写成 `toast('…')` 运行时
      //    直接抛 `toast is not a function`。（这个错是浏览器探针抓到的：当时 svelte-check 正在跑，
      //    我**在它跑的过程中改了文件**，它报的是改后那一版 ⇒ 绿了。跑检查时别同时改文件。）
      toast.success('账号已删除');
    } catch (error) {
      toastErr(error, '删除账号失败');
    }
  }

  async function downloadTemplate() {
    try {
      const blob = await downloadUserTemplate();
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement('a');
      anchor.href = url;
      // 与后端 `Content-Disposition` 的文件名保持一致:后端走 RFC 5987 用 `filename*` 下发中文名,
      // 前端这里显式设成同一个,免得各浏览器对 `filename*` 的支持差异导致存下来的名字不一致。
      anchor.download = '朴捷-员工导入模板.xlsx';
      anchor.click();
      URL.revokeObjectURL(url);
    } catch (error) {
      toastErr(error, '模板下载失败');
    }
  }

  async function submitImport() {
    if (!importFile) return;
    importing = true;
    importReport = null;
    try {
      importReport = (await importUsers(importFile)).data;
      await load(1);
    } catch (error) {
      toastErr(error, '导入失败');
    } finally {
      importing = false;
    }
  }

  // 原生 input[type=file] 没法跟 .btn 对齐,所以按钮只是转触发隐藏的 input
  // (沿用仓库既有写法,见 AttachmentField / FileComposer / wiki 附件)。
  function pickImport() {
    importInput?.click();
  }

  function onImportPicked(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const picked = input.files?.[0] ?? null;
    input.value = ''; // 先清空,否则同一个文件再选一次不会触发 change
    if (!picked) return;
    importFile = picked;
    void submitImport();
  }
</script>

{#if currentUser && currentUser.system_role !== 'super_admin'}
  <p class="state-box">只有超级管理员可以访问用户管理。</p>
{:else if !loading}
  <PageHeader title="用户" description={total ? `共 ${total} 个用户` : '员工账号与部门分配管理'}>
    {#snippet actions()}
      <button type="button" class="btn btn-secondary" onclick={downloadTemplate}>下载导入模板</button>
      <!-- 选完文件立即导入(与全站「选中即生效」一致),结果表格渲染在下方 -->
      <button type="button" class="btn btn-secondary" onclick={pickImport} disabled={importing}>
        {importing ? '导入中…' : '导入 Excel'}
      </button>
      <button type="button" class="btn btn-secondary" onclick={openCreate}>＋ 创建用户</button>
    {/snippet}
  </PageHeader>

  <input type="file" accept=".xlsx,.xls" hidden bind:this={importInput} onchange={onImportPicked} />

  <!-- 筛选区:与「任务」页同一套骨架(.filter-bar)。原先这里是个带边框的下沉面板 +
       一个显式「查询」按钮,而部门下拉和 checkbox 本来就即时生效 —— 按钮只对搜索框有意义,
       去掉后搜索框回车提交,其余控件选中即生效。 -->
  <div class="filter-bar">
    <form class="filter-search" onsubmit={(event) => { event.preventDefault(); void load(1); }}>
      <input class="field" bind:value={search} placeholder="搜索账号或姓名" aria-label="搜索账号或姓名" />
    </form>
    <DepartmentGroupSelect
      departments={departments}
      value={departmentFilter}
      placeholder="全部部门"
      ariaLabel="按部门筛选"
      onchange={(value) => { departmentFilter = String(value); void load(1); }}
    />
    <!-- 「包含已停用」是独立开关(可与其它筛选同时生效),用筛选开关的 on 态表达选中,
         不再是一个裸 checkbox —— 与任务页的「隐藏已完成」同一种控件语言。 -->
    <button class="btn" class:btn-muted={!includeInactive} class:filter-toggle={includeInactive} type="button" onclick={() => { includeInactive = !includeInactive; void load(1); }}>
      包含已停用
    </button>
    <button class="btn btn-secondary filter-reset" type="button" onclick={resetFilters} disabled={!hasFilters}>重置</button>
  </div>

  {#if importReport}
    <div class="import-summary">
      共 {importReport.total} 行，成功 {importReport.succeeded}，失败 {importReport.failed}
    </div>
    {#if importReport.rows.length}
      <div class="table-wrap">
        <table>
          <thead><tr><th>行号</th><th>账号</th><th>结果</th><th>说明</th></tr></thead>
          <tbody>
            {#each importReport.rows as row}
              <tr><td>{row.row_number}</td><td>{row.account || '—'}</td><td class={row.success ? 'ok' : 'bad'}>{row.success ? '成功' : '失败'}</td><td>{row.message}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}

  <div class="table-wrap">
    <table>
      <thead><tr><th>账号</th><th>姓名</th><th>角色</th><th>部门</th><th>状态</th><th>创建时间</th><th>操作</th></tr></thead>
      <tbody>
        {#each users as user}
          <tr>
            <td>{user.account}</td>
            <td>{user.display_name}</td>
            <td>{roleLabel(user.system_role)}</td>
            <td>{user.departments.map((item) => item.name).join(' / ') || '—'}</td>
            <td>{user.is_active ? '在职' : '已停用'}</td>
            <td class="muted">{new Date(user.created_at).toLocaleDateString()}</td>
            <td class="actions">
              <button class="btn btn-sm btn-muted" onclick={() => rename(user)}>改名</button>
              <button class="btn btn-sm btn-muted" onclick={() => changeDepartments(user)}>部门</button>
              <button class="btn btn-sm btn-muted" onclick={() => resetPassword(user)}>重置密码</button>
              <button class="btn btn-sm btn-danger" onclick={() => toggleActive(user)}>{user.is_active ? '停用' : '启用'}</button>
              <button class="btn btn-sm btn-danger" onclick={() => removeUser(user)}>删除</button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="7"><EmptyState title="没有匹配的用户" size="sm" /></td></tr>
        {/each}
      </tbody>
    </table>
  </div>

  <Pager page={page} hasMore={hasMore} {loading} onpage={(p) => void load(p)} />

  <Modal open={createOpen} title="新增员工" onClose={() => (createOpen = false)}>
    <form id="user-create-form" class="form-stack" onsubmit={submitCreate}>
      <label>
        <span>登录账号</span>
        <input bind:value={account} placeholder="2-64 字符" />
      </label>
      <label>
        <span>姓名</span>
        <input bind:value={displayName} placeholder="姓名" />
      </label>
      <label>
        <span>初始密码</span>
        <input bind:value={password} type="password" placeholder="8-128 位" />
      </label>
      <label>
        <span>角色</span>
        <Dropdown
          value={role}
          options={[
            { value: 'user', label: '员工' },
            { value: 'super_admin', label: '超级管理员' }
          ]}
          ariaLabel="角色"
          class="boxed"
          onselect={pickRole}
        />
      </label>
      <div class="field-group">
        <span class="group-label">所属部门</span>
        <DepartmentGroupSelect
          departments={departments}
          value={selectedDepartments}
          multiple
          ariaLabel="所属部门"
          onchange={(ids) => (selectedDepartments = ids as string[])}
        />
        <small class="muted">{departments.length ? '不选则不归属部门' : '还没有部门，可先到「部门」页面创建。'}</small>
      </div>
    </form>
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (createOpen = false)}>取消</button>
      <button class="btn btn-primary" type="submit" form="user-create-form" disabled={saving}>
        {saving ? '保存中…' : '创建用户'}
      </button>
    {/snippet}
  </Modal>

  <Modal open={!!createdCredentials} title="员工创建成功" onClose={() => (createdCredentials = null)}>
    {#if createdCredentials}
      <p class="modal-hint">初始密码只在这次展示，请复制后转交给「{createdCredentials.displayName}」，其首次登录会被要求改密。</p>
      <dl class="credential-list">
        <div><dt>登录地址</dt><dd>{window.location.origin}/login</dd></div>
        <div><dt>账号</dt><dd>{createdCredentials.account}</dd></div>
        <div><dt>姓名</dt><dd>{createdCredentials.displayName}</dd></div>
        <div><dt>初始密码</dt><dd class="credential-password">{createdCredentials.password}</dd></div>
      </dl>
    {/if}
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (createdCredentials = null)}>完成</button>
      <button class="btn btn-primary" type="button" onclick={() => void copyCredentials()} title={credCopyState === 'ok' ? '已复制账号信息' : credCopyState === 'fail' ? '复制失败，请手动选择' : '复制账号信息'} aria-label="复制账号信息">
        <Icon name={credCopyState === 'ok' ? 'check' : credCopyState === 'fail' ? 'alert' : 'copy'} size={14} />
      </button>
    {/snippet}
  </Modal>

  <Modal open={!!deptEditUser} title="调整部门归属" onClose={() => (deptEditUser = null)}>
    {#if deptEditUser}
      <p class="modal-hint">{deptEditUser.display_name}（{deptEditUser.account}） · 全不选即移出所有部门</p>
      <DepartmentGroupSelect
        departments={departments}
        value={deptEditIds}
        multiple
        ariaLabel="所属部门"
        onchange={(ids) => (deptEditIds = ids as string[])}
      />
    {/if}
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (deptEditUser = null)}>取消</button>
      <button class="btn btn-primary" type="button" onclick={saveDepartments} disabled={savingDepartments}>
        {savingDepartments ? '保存中…' : '保存'}
      </button>
    {/snippet}
  </Modal>
{/if}

<style>
  /* .filter-bar / .filter-search / .filter-reset / .filter-toggle 已统一在 components.css */
  /* 标签文字走全站统一写法(<span> + secondary + 500)。
     「所属部门」那组不挂在 <label> 上,用 .field-group / .group-label 承载 —— 与 wiki 页同一写法,
     它的骨架(display/gap)与标签样式现在都由 components.css 的
     `.form-stack .field-group` / `.form-stack .group-label` 提供,页面不必再写。
     ⚠️ 千万别改回 class="field":那是 components.css 的表单控件全局类,
     会让这个 div 额外吃到 border / 下沉底色 / min-height 36px,
     整组(标签+下拉+提示)被画成一个「假输入框」。wiki 页 2026-09-30 踩过同一个坑。 */
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
  .form-stack small { font-weight: 400; }
  .import-summary { margin-top: 12px; font-weight: 500; font-size: 13px; }
  .table-wrap { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th { text-align: left; padding: 8px 10px; color: var(--color-text-muted); font-size: 12px; border-bottom: 1px solid var(--color-border); white-space: nowrap; font-weight: 500; }
  td { padding: 10px; border-bottom: 1px solid var(--color-border-weak); vertical-align: top; }
  td.actions { white-space: nowrap; }
  td.actions button { margin-right: 4px; }
  .ok { color: var(--color-success); font-weight: 500; }
  .bad { color: var(--color-danger); font-weight: 500; }
  .muted { color: var(--color-text-muted); font-size: 12px; }
  .modal-hint { margin: 0 0 10px; }
  .credential-list { margin: 0; display: grid; gap: 8px; }
  .credential-list > div { display: flex; gap: 12px; font-size: 13px; }
  .credential-list dt { flex: none; width: 64px; color: var(--color-text-muted); }
  .credential-list dd { margin: 0; word-break: break-all; }
  .credential-password { font-family: var(--font-mono, monospace); font-weight: 500; }
  .state-box { text-align: center; color: var(--color-text-muted); padding: 32px 0; }
</style>
