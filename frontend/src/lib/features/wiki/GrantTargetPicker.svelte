<script lang="ts">
  import Icon from '$lib/components/icons/Icon.svelte';
  import { orgTree } from './org-tree.svelte';
  import type { DepartmentView, OrgTreeMember } from '$lib/api/types';
  import type { GrantTarget } from './grants';

  /**
   * 授权对象选择器：**组织架构树 + 成员 + 搜索**。
   *
   * 交互约定（用户 2026-10-08 定）：
   * - **点部门那一行 = 选中这个部门**；点左边的箭头 = 展开 / 收起。
   *   两件事分开，免得「想选部门，结果先展开了一次」。
   * - 展开后列出该部门的**直属**成员，点人 = 选这个人。
   *   ⚠️ 已停用（`is_active === false`）的账号**不列出** —— 给一个登不上来的账号授权没有意义。
   *      2026-10-08 用户指出后改（原先「列出但 disabled」）。只滤**选择器**，不滤 `org-tree` 接口。
   * - 顶部搜索框同时匹配 部门名 / 部门路径 / 成员姓名 / 登录账号；
   *   搜索期间整棵树强制展开，只留命中的分支。
   *
   * ⚠️ 数据来自 `orgTree`（`GET /departments/org-tree`，**任何登录用户**可调），
   *    不是 `listDepartments()` —— 后者对非超管只有自己那棵子树，会选不到别的部门的人。
   * ⚠️ 组件**只管选**：请求、toast、错误处理由 `GrantEditor` / 调用方负责。
   * ⚠️ 面板里**每个按钮都必须 `type="button"`** —— 新建目录弹窗把整段包在 `<form>` 里，
   *    漏一个就会变成「点一下顺手提交了表单」。
   */
  let {
    value = null,
    onselect,
    disabled = false
  }: {
    value?: GrantTarget | null;
    onselect: (target: GrantTarget) => void;
    disabled?: boolean;
  } = $props();

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLElement | null>(null);
  let searchEl = $state<HTMLInputElement | null>(null);
  let open = $state(false);
  let keyword = $state('');
  /** 手工展开的部门 id。搜索期间不用它（那时整棵强制展开）。 */
  let expanded = $state<Set<string>>(new Set());
  let panel = $state<{ top: string; bottom: string; left: string; width: string; maxHeight: string } | null>(null);

  /** 部门 id → 它的子部门。**顺序沿用后端**（sort_order, name, id），不再重排。 */
  const byParent = $derived.by(() => {
    const known = new Set(orgTree.departments.map((d) => d.id));
    const map = new Map<string | null, DepartmentView[]>();
    for (const dept of orgTree.departments) {
      // 父部门被删掉时（接口只返回活跃部门）把这个节点当根，别让它整枝消失
      const parent = dept.parent_id && known.has(dept.parent_id) ? dept.parent_id : null;
      const bucket = map.get(parent);
      if (bucket) bucket.push(dept);
      else map.set(parent, [dept]);
    }
    return map;
  });
  const roots = $derived(byParent.get(null) ?? []);

  const kw = $derived(keyword.trim().toLowerCase());
  const searching = $derived(kw.length > 0);

  /** 名字或**路径**命中关键词的部门。路径也匹配：「研发 / 前端」能被「研发」搜到。 */
  const matchedDeptIds = $derived.by(() => {
    if (!searching) return null;
    const hit = new Set<string>();
    for (const dept of orgTree.departments) {
      if (dept.name.toLowerCase().includes(kw) || dept.path_names.join(' / ').toLowerCase().includes(kw)) hit.add(dept.id);
    }
    return hit;
  });

  function memberMatches(member: OrgTreeMember): boolean {
    if (!searching) return true;
    return member.display_name.toLowerCase().includes(kw) || member.account.toLowerCase().includes(kw);
  }

  /**
   * 该部门的**可授权**成员：滤掉已停用（`is_active === false`）的账号。
   *
   * ⚠️ 只滤**选择器**，不滤 `org-tree` 接口 —— 接口是「公司组织架构」（全量可见，
   *    2026-10-08 定的口径），部门管理页要能看到停用成员；而这里是「给谁授权」，
   *    给登不上来的账号授权没有意义，纯噪音（2026-10-08 用户指出后改）。
   * ⚠️ **三个用处必须同源**：渲染成员行 / `deptVisible`（搜索命中）/ `canExpand`（有没有东西可展开）。
   *    只改渲染那处 ⇒ 搜一个停用的人，仍会把整枝部门搜出来，展开后却是空的。
   */
  const activeMembersOf = (deptId: string) => orgTree.membersOf(deptId).filter((m) => m.is_active);

  /** 该部门是否该出现在结果里：自己命中 / 有成员命中 / 任一后代命中。 */
  function deptVisible(dept: DepartmentView): boolean {
    if (!searching) return true;
    if (matchedDeptIds?.has(dept.id)) return true;
    if (activeMembersOf(dept.id).some(memberMatches)) return true;
    return (byParent.get(dept.id) ?? []).some(deptVisible);
  }

  const visibleRoots = $derived(roots.filter(deptVisible));

  const childrenOf = (id: string) => byParent.get(id) ?? [];
  /** 搜索期间强制展开 —— 否则命中的深层节点根本看不见。 */
  const isExpanded = (id: string) => searching || expanded.has(id);
  const canExpand = (dept: DepartmentView) => childrenOf(dept.id).length > 0 || activeMembersOf(dept.id).length > 0;

  function toggleExpand(id: string) {
    const next = new Set(expanded);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    expanded = next;
  }

  function openPanel() {
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    // 树比普通下拉宽：给个 300px 的下限，但不许超出视口
    const width = Math.min(Math.max(Math.round(rect.width), 300), window.innerWidth - 24);
    const spaceBelow = window.innerHeight - rect.bottom;
    const upward = spaceBelow < 280 && rect.top > spaceBelow;
    const left = Math.min(Math.max(8, Math.round(rect.left)), Math.max(8, window.innerWidth - width - 8));
    panel = {
      top: upward ? '' : `${Math.round(rect.bottom + 6)}px`,
      bottom: upward ? `${Math.round(window.innerHeight - rect.top + 6)}px` : '',
      left: `${left}px`,
      width: `${width}px`,
      maxHeight: `${Math.min(upward ? rect.top - 12 : spaceBelow - 12, 360)}px`
    };
    open = true;
    // 打开才拉数据：这个组件在弹窗里是常驻的，别在页面加载时就发请求
    void orgTree.ensure();
  }

  function close() {
    open = false;
    keyword = '';
  }

  function pickDept(dept: DepartmentView) {
    onselect({ type: 'department', department_id: dept.id, label: dept.name });
    close();
  }

  function pickMember(member: OrgTreeMember) {
    onselect({ type: 'user', account: member.account, label: member.display_name });
    close();
  }

  function onWindowPointerDown(event: MouseEvent) {
    if (!open) return;
    const target = event.target as Node;
    if (triggerEl?.contains(target) || panelEl?.contains(target)) return;
    close();
  }

  function onWindowKeydown(event: KeyboardEvent) {
    if (open && event.key === 'Escape') close();
  }

  /**
   * 面板是 `position: fixed` + 打开时**只算一次**坐标（`openPanel()`）⇒ 触发框一旦相对视口
   * 动了，面板就留在原地。2026-10-08 实测（视口 1280×720、注入长列表让抽屉可滚）：
   * - 抽屉滚 200px ⇒ 触发框 `top 191 → -9`（滚出可视区），面板 `top 233 → 233` **一动不动**，
   *   间隙从 6px 变成 **206px** —— 面板飘在「已授权」列表中间；
   * - 视口 1280 → 820 ⇒ 触发框 `left 993 → 533`，面板 `left 972 → 972`，
   *   右边缘超出视口 **452px**（大半个面板跑到屏幕外）。
   * ⇒ 处置与 `Dropdown.svelte`（:127-128）**同款**：容器一滚 / 窗口一改尺寸就收掉面板。
   *
   * ⚠️ `scroll` **不冒泡**，必须用**捕获**阶段才收得到祖先容器的滚动 ——
   *    `<svelte:window onscroll>` 只能收到 document 自己的滚动，抽屉 / 弹窗体滚了它听不到。
   * ⚠️ 这里**比 `Dropdown` 多一句**：排除面板**自己**内部的滚动。
   *    `Dropdown` 是直接把 `close` 挂上去的，但它的面板很短；这个面板的 `.gt-body`
   *    装的是**长组织架构树**，「在面板里滚着找部门」是主要用法 ——
   *    不排除就会「滚一下自己就关了」。⚠️ 滚的是 `.gt-body`（不是 `.gt-panel` 本身），
   *    所以判据得用 `contains` 而不是 `=== panelEl`。
   */
  $effect(() => {
    if (!open) return;
    const onScroll = (event: Event) => {
      if (panelEl?.contains(event.target as Node)) return;
      close();
    };
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', close);
    return () => {
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', close);
    };
  });

  // 打开时聚焦搜索框（与 Dropdown 同一套做法）
  $effect(() => {
    if (open) searchEl?.focus();
  });
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<button
  type="button"
  class="gt-trigger"
  class:open
  bind:this={triggerEl}
  aria-haspopup="dialog"
  aria-expanded={open}
  aria-label="选择授权对象（部门或成员）"
  {disabled}
  onclick={() => (open ? close() : openPanel())}
>
  {#if value}
    <span class="gt-kind">{value.type === 'department' ? '部门' : '用户'}</span>
    <span class="gt-label">{value.label}</span>
  {:else}
    <span class="gt-label empty">选择部门或成员</span>
  {/if}
  <span class="gt-chevron" class:open aria-hidden="true"></span>
</button>

{#if open && panel}
  <div
    class="gt-panel"
    bind:this={panelEl}
    style={`top:${panel.top};bottom:${panel.bottom};left:${panel.left};width:${panel.width};max-height:${panel.maxHeight}`}
  >
    <div class="gt-search">
      <Icon name="search" size={13} />
      <input
        type="text"
        bind:value={keyword}
        bind:this={searchEl}
        placeholder="搜索部门 / 姓名 / 账号"
        aria-label="搜索部门或成员"
        onkeydown={(event) => {
          // ⚠️ 回车不能提交外层表单（新建目录弹窗把这段包在 <form> 里）
          if (event.key === 'Enter') event.preventDefault();
          // ⚠️⚠️ Escape 必须**在这里自己收面板**，只 stopPropagation 是不够的。
          //    输入框是事件的**起点**，这里的 stopPropagation 会挡住 window 上**所有**冒泡监听 ——
          //    面板自己的 `onWindowKeydown`（下面那个 close()）和 `ModalSheet` 的关弹窗
          //    **都挂在 window**，于是一个都收不到 ⇒ Escape 变成**空操作**（面板不关、弹窗也不关）。
          //    2026-10-08 实测（CDP 真键盘 + 三段计数器）：焦点在搜索框时 input=1 / document=0 / window=0。
          //    现在：停冒泡只负责「别把弹窗一起关了」，收面板自己来。
          //    ⚠️ 面板一开就 `$effect` 聚焦这个输入框 ⇒ 这是 Escape 的**常规路径**，不是边角。
          if (event.key === 'Escape') {
            event.stopPropagation();
            close();
          }
        }}
      />
    </div>

    <div class="gt-body">
      {#if orgTree.loading && !orgTree.loaded}
        <p class="gt-note">正在加载组织架构…</p>
      {:else if orgTree.error}
        <p class="gt-note err">
          {orgTree.error}
          <button class="gt-retry" type="button" onclick={() => void orgTree.ensure()}>重试</button>
        </p>
      {:else if !visibleRoots.length}
        <p class="gt-note">{searching ? '没有匹配的部门或成员' : '还没有部门。可以直接输入账号授权。'}</p>
      {:else}
        {#each visibleRoots as dept (dept.id)}
          {@render deptNode(dept, 0)}
        {/each}
      {/if}
    </div>
  </div>
{/if}

{#snippet deptNode(dept: DepartmentView, depth: number)}
  <div class="gt-node">
    <div class="gt-row" style:--depth={depth}>
      <button
        class="gt-caret"
        type="button"
        aria-label={isExpanded(dept.id) ? `收起 ${dept.name}` : `展开 ${dept.name}`}
        aria-expanded={isExpanded(dept.id)}
        disabled={searching || !canExpand(dept)}
        onclick={() => toggleExpand(dept.id)}
      >
        <svg
          class="chevron"
          class:open={isExpanded(dept.id)}
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="m9 5 7 7-7 7" />
        </svg>
      </button>
      <button
        class="gt-pick dept"
        type="button"
        title={`选择部门「${dept.path_names.length ? dept.path_names.join(' / ') : dept.name}」`}
        onclick={() => pickDept(dept)}
      >
        <Icon name="departments" size={13} />
        <span class="gt-name">{dept.name}</span>
      </button>
    </div>

    {#if isExpanded(dept.id)}
      {#each activeMembersOf(dept.id).filter(memberMatches) as member (member.user_id)}
        <button
          class="gt-row member"
          type="button"
          style:--depth={depth + 1}
          title={`选择 ${member.display_name}（${member.account}）`}
          onclick={() => pickMember(member)}
        >
          <Icon name="users" size={13} />
          <span class="gt-name">{member.display_name}</span>
          <span class="gt-account">{member.account}</span>
        </button>
      {/each}
      {#each childrenOf(dept.id).filter(deptVisible) as child (child.id)}
        {@render deptNode(child, depth + 1)}
      {/each}
    {/if}
  </div>
{/snippet}

<style>
  /* ── 触发框：与 `.field` / `Dropdown.boxed` 同一视觉（sunken 底、36px、同圆角）── */
  .gt-trigger {
    display: flex; align-items: center; gap: 8px;
    width: 100%; min-height: 36px; box-sizing: border-box; padding: 6px 10px;
    border: 1px solid var(--color-border); border-radius: var(--radius-md);
    background: var(--color-surface-sunken); color: var(--color-text);
    font-size: 13px; text-align: left; cursor: pointer; min-width: 0;
    transition: border-color var(--transition-fast);
  }
  .gt-trigger:hover:not(:disabled), .gt-trigger.open { border-color: var(--color-border-strong); }
  .gt-trigger:disabled { opacity: 0.55; cursor: not-allowed; }
  .gt-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .gt-label.empty { color: var(--color-text-muted); }
  .gt-kind {
    flex: none; font-size: 11px; padding: 1px 8px; border-radius: 999px;
    background: var(--color-hover); color: var(--color-text-secondary);
  }
  .gt-chevron {
    flex: none; width: 8px; height: 8px;
    border-right: 1.5px solid var(--color-text-muted);
    border-bottom: 1.5px solid var(--color-text-muted);
    transform: rotate(45deg) translateY(-2px);
    transition: transform var(--transition-fast), border-color var(--transition-fast);
  }
  .gt-trigger:hover .gt-chevron, .gt-trigger.open .gt-chevron { border-color: var(--color-text-secondary); }
  .gt-chevron.open { transform: rotate(225deg) translateY(-1px); }

  /* ── 面板 ── */
  .gt-panel {
    position: fixed; z-index: 1100; display: flex; flex-direction: column;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md); box-shadow: var(--shadow-popover); overflow: hidden;
  }
  .gt-search {
    display: flex; align-items: center; gap: 6px; flex: none;
    padding: 8px 10px; border-bottom: 1px solid var(--color-border-weak);
    color: var(--color-text-muted);
  }
  .gt-search input {
    flex: 1; min-width: 0; border: 0; background: transparent;
    color: var(--color-text); font-size: 13px; outline: none;
  }
  .gt-body { flex: 1; min-height: 0; overflow-y: auto; padding: 6px; }

  .gt-row {
    display: flex; align-items: center; gap: 6px; width: 100%;
    padding-left: calc(4px + var(--depth, 0) * 14px);
    box-sizing: border-box;
  }
  /* 箭头位固定 20px：部门行 = 箭头 + 「选部门」按钮；成员行整行就是按钮 */
  .gt-caret {
    flex: none; display: inline-flex; align-items: center; justify-content: center;
    width: 20px; height: 24px; padding: 0; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); cursor: pointer;
  }
  .gt-caret:hover:not(:disabled) { background: var(--color-hover); color: var(--color-text); }
  .gt-caret:disabled { opacity: 0.3; cursor: default; }
  .chevron { width: 10px; height: 10px; transition: transform var(--transition-fast); }
  .chevron.open { transform: rotate(90deg); }

  .gt-pick {
    flex: 1; display: flex; align-items: center; gap: 6px; min-width: 0;
    padding: 5px 8px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text); font-size: 13px;
    text-align: left; cursor: pointer;
  }
  .gt-pick:hover { background: var(--color-primary-soft); }
  .gt-pick :global(svg) { color: var(--color-text-muted); flex: none; }

  .gt-row.member {
    padding-top: 5px; padding-bottom: 5px; padding-right: 8px;
    border: 0; border-radius: var(--radius-sm); background: transparent;
    color: var(--color-text); font-size: 13px; text-align: left; cursor: pointer;
  }
  .gt-row.member:hover { background: var(--color-primary-soft); }
  .gt-row.member :global(svg) { color: var(--color-text-muted); flex: none; }
  .gt-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .gt-account { flex: none; margin-left: auto; color: var(--color-text-muted); font-size: 11px; }
  .gt-note { margin: 0; padding: 12px 10px; color: var(--color-text-muted); font-size: 12.5px; line-height: 1.6; }
  .gt-note.err { color: var(--color-danger); }
  .gt-retry {
    margin-left: 6px; border: 0; background: none; padding: 0;
    color: var(--color-primary-strong); font-size: 12.5px; cursor: pointer; text-decoration: underline;
  }
</style>
