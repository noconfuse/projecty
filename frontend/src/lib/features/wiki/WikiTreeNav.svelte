<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { wikiTree, type ScopeKey } from './wiki-tree.svelte';
  import type { WikiView, WikiFolderView } from '$lib/api/wikis';
  import type { DepartmentView } from '$lib/api/types';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';

  /**
   * 主导航侧栏的知识库文档目录:
   * 进入 /wiki 时由 AppShell 渲染,替换原导航菜单。
   * 顶部 tab:「组织」(个人文档 + 部门树) /「项目」(项目文档懒加载)。
   *
   * 侧栏节点可以有目录(folder)。目录内是文档;**没归目录的散文档与目录同层平铺**
   * (资源管理器的排法:目录在前、散文件在后)。2026-10-01 之前散文档被收进一个叫
   * 「未分类」的折叠节点里,而且只要**有散文档**就渲染(不要求有目录),白白多一层 —— 已去掉。
   * 每个 scope 分组节点 hover 显示 ＋按钮 → 就地新建目录或文档;
   * 目录行 hover 显示 ✎ / 🗑 → 重命名 / 删除。
   *
   * ⚠️ 行内操作图标 2026-10-02 起**统一换成 `Icon.svelte` 的 SVG**（`plus` / `folder` /
   *    `pencil` / `trash`），此前是 emoji/文字字形（`＋ ✎ 📁 🗑`）。换的原因是**功能性**的：
   *    彩色 emoji（`📁` `🗑`）**不吃 CSS `color`** —— 实测把 `.icon-btn` 强制成红色，
   *    `＋`/`✎` 的像素变了、`🗑` **一个像素都没变**。于是 `.icon-btn.danger:hover` 里那句
   *    `color: var(--color-danger)` 对 🗑 是**死代码**，悬停只有一圈 8% 红底。
   *    本文件其余注释里出现的 ＋/✎/🗑/📁 只是**动作代称**，不代表真实字形。
   *
   * ⚠️ 这些按钮**只派发事件**(wiki:create-doc / create-folder / rename-folder /
   *    delete-folder / folder-perms),真正的请求与弹窗在 `WikiTreeActions.svelte` 里 —— 它挂在
   *    AppShell 顶层(与 SearchPalette 同层),不放侧栏内部:侧栏是 overflow-y:auto
   *    的滚动容器,弹窗不该跟着滚。2026-10-01 之前这四个事件**一个监听者都没有**,
   *    点了等于往空气里喊。
   *
   * ⚠️ 「新建文档」**不是弹窗**:点了就用占位标题建好、跳到编辑器,
   *    新文档那一条因为已经选中所以自带高亮;名字在右侧标题框里改,改的时候这里跟着变
   *    (见 `WikiTreeActions` 与 `wiki-tree.svelte.ts` 的 `setDocTitle`)。
   *
   * ⚠️ 部门节点的 ＋/📁 只在「我直接所属的部门」上显示(`wikiTree.canWriteDept`):
   *    侧栏列的是「我可见的部门」= 直接所属 + 全部子孙,而子孙部门**只读**。
   *    不加这层判断,用户会在只读部门上看到 ＋ 然后必然报错。
   *    ⚠️ **超管是例外**(`canWriteDept` 里的 `meStore.isAdmin`):超管不受部门边界限制,
   *    每个部门都显示 ＋/📁。后端两处都已对齐 —— `folders::create_folder` 与
   *    `service::create` 的部门分支都判 `if !is_super_admin`(2026-10-08 补上,此前**只有目录侧有**,
   *    文档侧漏了 ⇒ 超管点「新建文档」会吃 400「只能挂到自己所属的部门」)。
   */
  type TabKey = 'org' | 'project';
  let tab = $state<TabKey>('org');

  /**
   * 展开节点集合。key 必须和下面 `toggle(...)` 传的**逐字一致**,否则就是死键:
   *  - 分组: `scope:{scope}:{scope_id ?? 'null'}`(如 `scope:global:null`)
   *  - 部门: `dept:{deptId}`
   *  - 项目: `proj:{projectId}`
   *  - 目录: `folder:{folderId}`
   *
   * ⚠️ 2026-10-01 修:初始值原来是 `new Set(['personal'])`,但全文件**没有一处**用
   *    'personal' 这个 key —— 也就是说「个人文档」一直默认是收起的,那行等于没写。
   *    已换成真 key。
   */
  let expanded = $state<Set<string>>(new Set(['scope:global:null']));

  const currentWikiId = $derived(page.params.wikiId ?? '');

  onMount(() => {
    if (!wikiTree.loaded) wikiTree.loadAll();
  });

  function toggle(key: string) {
    const next = new Set(expanded);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    expanded = next;
  }

  function toggleProject(projectId: string) {
    const key = `proj:${projectId}`;
    if (!expanded.has(key)) wikiTree.loadProjectDocs(projectId);
    toggle(key);
  }

  function openDoc(doc: WikiView) {
    goto(`/wiki/${doc.id}`);
  }

  /** 幂等展开一个节点 */
  function expand(key: string) {
    if (expanded.has(key)) return;
    const next = new Set(expanded);
    next.add(key);
    expanded = next;
  }

  /**
   * 新建前先把**父节点**展开 —— 否则东西建好了、页面也跳过去了,但父节点收着,
   * 用户根本看不见(用户 2026-10-01 报的就是这个:「未展开的节点点加号新建应该自动展开」)。
   * 资源管理器也是这个行为:在收起的文件夹里新建,它会自己展开。
   *
   * 归属 → 该展开谁:
   *  - 带 folder_id(在目录里建) → 那个目录 `folder:{id}`
   *  - scope=global              → 「个人文档」分组 `scope:global:null`
   *  - scope=department          → 那个部门 `dept:{scope_id}`
   *  - scope=project             → 那个项目 `proj:{scope_id}`
   */
  function expandParentOf(scope: string, scope_id: string | null, folder_id: string | null = null) {
    if (folder_id) return expand(folderKey(folder_id));
    if (scope === 'department' && scope_id) return expand(`dept:${scope_id}`);
    if (scope === 'project' && scope_id) return expand(`proj:${scope_id}`);
    expand(`scope:${scope}:${scope_id ?? 'null'}`);
  }

  /**
   * 把树展开到「当前打开的那篇文档」所在的位置。
   *
   * ⚠️ 先切到文档所在的 **tab**:tab 是纯本地状态(默认「组织」),不切的话,
   *    下面展开的 `proj:{id}` 渲染在「项目」tab 下,用户照样看不见 ——
   *    从项目页点文档进来报的就是这个(2026-10-02)。
   *    写 `tab` 安全:本 effect 不读 `tab`,不会自触发;`setActiveDoc` 按值去重,
   *    用户之后手动切 tab 也不会被覆盖回来。
   * ⚠️ 部门树是**嵌套**的:只展开叶子部门没用,它的祖先链得全部展开,那个节点才露得出来。
   * ⚠️ 项目文档是**懒加载**的:除了展开 `proj:{id}`,还得 `loadProjectDocs()`,
   *    否则节点会一直停在「加载中…」。
   */
  function revealDoc(
    loc: { scope: string; scope_id: string | null; folder_id: string | null; is_builtin: boolean },
    depts: DepartmentView[]
  ) {
    tab = loc.scope === 'project' ? 'project' : 'org';
    // ⚠️ 内置手册要**先判**：它的 `scope` 也是 `global`，走下面的 `scope === 'global'` 分支
    //    只会展开「个人文档」——而手册根本不在那个组里（它在 `builtin:manual` 组下），
    //    结果是「点开手册 → 侧栏不展开、看不见当前文档」。判据是 `is_builtin`，不是 scope。
    if (loc.is_builtin) {
      expand('builtin:manual');
      return;
    }
    if (loc.scope === 'global') {
      expand('scope:global:null');
    } else if (loc.scope === 'department' && loc.scope_id) {
      let cur = depts.find((d) => d.id === loc.scope_id);
      while (cur) {
        expand(`dept:${cur.id}`);
        const parentId = cur.parent_id;
        cur = parentId ? depts.find((d) => d.id === parentId) : undefined;
      }
    } else if (loc.scope === 'project' && loc.scope_id) {
      expand(`proj:${loc.scope_id}`);
      void wikiTree.loadProjectDocs(loc.scope_id);
    }
    if (loc.folder_id) expand(folderKey(loc.folder_id));
  }

  /**
   * 编辑器页把「当前打开的文档」写进 store,这里跟着把树展开到它。
   *
   * ⚠️ 依赖面**只允许**是 `activeDoc` + `departments`,其余一律 `untrack` 包住:
   *    `expand()` 内部会读 `expanded`,而它又写 `expanded` —— 不包住就会自己触发自己。
   *    (`loadProjectDocs()` 写 `projectDocs` 发生在 await 之后,本来就不在依赖图里。)
   * ⚠️ 必须依赖 `departments`:部门树是**异步**到的,到齐后要重跑一次,
   *    否则祖先链走不全(只展开了叶子部门,而它爹还收着,等于没展开)。
   */
  $effect(() => {
    const doc = wikiTree.activeDoc;
    const depts = wikiTree.departments;
    if (!doc) return;
    untrack(() => revealDoc(doc, depts));
  });

  /**
   * 侧栏节点的 ＋/📁 按钮 → **先展开父节点**(让新建出来的东西一眼可见),再 dispatch CustomEvent。
   * 请求与输入框仍在 `WikiTreeActions.svelte`,这里只负责「把门打开」。
   */
  function emitCreateDoc(scope: string, scope_id: string | null = null, folder_id: string | null = null) {
    expandParentOf(scope, scope_id, folder_id);
    window.dispatchEvent(
      new CustomEvent('wiki:create-doc', { detail: { scope, scope_id, folder_id } })
    );
  }
  function emitCreateFolder(scope: string, scope_id: string | null = null) {
    expandParentOf(scope, scope_id);
    window.dispatchEvent(
      new CustomEvent('wiki:create-folder', { detail: { scope, scope_id } })
    );
  }
  /**
   * 这个目录能不能管授权?判据与后端 `folders::require_folder_grant_manager` 对齐:
   *  - 项目目录不支持(项目权限由项目成员决定,不另开例外通道);
   *  - 内置手册目录不支持(它对任何人不可写,授出去的权限是空头支票);
   *  - 只有目录创建者或超管能管。
   * 这里只管按钮显不显示,服务端仍是最终裁决。
   */
  function canManageFolderGrants(folder: WikiFolderView): boolean {
    return (
      folder.scope !== 'project' &&
      !builtinFolderIds.has(folder.id) &&
      (folder.created_by === meStore.current?.id || meStore.isAdmin)
    );
  }

  function emitFolderPerms(folder: WikiFolderView) {
    window.dispatchEvent(new CustomEvent('wiki:folder-perms', { detail: folder }));
  }

  function emitRenameFolder(folder: WikiFolderView) {
    window.dispatchEvent(new CustomEvent('wiki:rename-folder', { detail: folder }));
  }
  function emitDeleteFolder(folder: WikiFolderView) {
    window.dispatchEvent(new CustomEvent('wiki:delete-folder', { detail: folder }));
  }
  /** 删除文档。⚠️ 不在这里弹确认框 —— 侧栏只派发，确认与请求都在 `WikiTreeActions`。 */
  function emitDeleteDoc(doc: WikiView) {
    window.dispatchEvent(new CustomEvent('wiki:delete-doc', { detail: doc }));
  }

  /** 部门 id 集合。⚠️ 数据源是 `org-tree`（全公司），见 `wiki-tree.svelte.ts` 的 `reloadCore`。 */
  const deptIds = $derived(new Set(wikiTree.departments.map((d) => d.id)));
  /** 父部门不在集合里（被删）时把这个节点当根，别让它整枝消失。
   *  与 `GrantTargetPicker.svelte` 的 `byParent` 同一行房规。 */
  const deptParent = (d: DepartmentView) => (d.parent_id && deptIds.has(d.parent_id) ? d.parent_id : null);
  const rootDepts = $derived(wikiTree.departments.filter((d) => deptParent(d) === null));
  const childDepts = (id: string) => wikiTree.departments.filter((d) => deptParent(d) === id);

  // ——— 内置只读内容（产品使用手册）与「个人文档」分栏 ———
  //
  // 手册的 `scope` 是 `global`（和「个人文档」同一个 scope），只按 scope 分组会把它
  // 混进「个人文档」里（用户 2026-10-07 报的就是这个）。判据只能是服务端的 `is_builtin`。

  /**
   * 装着内置文档的目录 id。手册那个目录在 `global` 目录列表里（`folders.rs` 对所有人列它），
   * 不能当个人目录渲染 —— 否则「个人文档」下会再出现一行「产品使用手册」。
   *
   * ⚠️ 这里是从**文档**反推目录，不是从目录自己的标记反推（`WikiFolderView` 没有内置标记字段）。
   *    两条退化路径都**实测过**，都不会让文档从侧栏消失：
   *    ① 目录被删（`folders.rs::delete_folder` 会把里面文档的 `folder_id` 置 null）⇒
   *       这个集合为空（`personalFolders` 于是不再过滤任何目录），11 篇仍平铺在内置组下
   *       （实测 11/11 篇可见；组名是**固定文案**，与目录在不在无关）；
   *    ② 后端还是旧二进制（响应里没有 `is_builtin`）⇒ `builtinDocs` 为空 ⇒ 手册目录照旧
   *       渲染在「个人文档」下 —— 也就是**改动前的样子**，不是新坏的行为。
   */
  const builtinFolderIds = $derived(
    new Set(wikiTree.builtinDocs.map((d) => d.folder_id).filter((x): x is string => !!x)),
  );

  /** 「个人文档」分组里要渲染的个人目录：把手册那个目录摘出去（它由内置分组自己表达）。 */
  const personalFolders = $derived(
    wikiTree.getFolders('global', null).filter((f) => !builtinFolderIds.has(f.id)),
  );

  /**
   * 内置分组的名字。**固定文案，不取目录名**（用户 2026-10-08 决定统一成「使用手册」）——
   * 三处叫法原来不一致：目录名是「产品使用手册」（`manual.rs::MANUAL_FOLDER_NAME`）、
   * 11 篇的标题是「使用手册 · NN」、首页的归属标签也是「使用手册」。
   *
   * ⚠️ **不能靠改后端那个目录名来统一**：`ensure_folder` 是**按名字认领**目录的
   *    （`.filter(wiki_folders::Column::Name.eq(MANUAL_FOLDER_NAME))`），改了名字它认不回来
   *    ⇒ 下次启动新建一个「使用手册」目录、旧的「产品使用手册」留成空目录。
   */
  const builtinLabel = '使用手册';

  /** 把 docs 按 folder_id 分组: { folders: WikiFolderView[] → 各自的文档, uncategorized: WikiView[] } */
  function groupByFolder(docs: WikiView[], folders: WikiFolderView[]) {
    const byFolder: Record<string, WikiView[]> = {};
    const uncategorized: WikiView[] = [];
    for (const d of docs) {
      if (d.folder_id) (byFolder[d.folder_id] ??= []).push(d);
      else uncategorized.push(d);
    }
    return { folders, byFolder, uncategorized };
  }

  /** 生成节点的目录 key,用于 expanded */
  function folderKey(folderId: string) {
    return `folder:${folderId}`;
  }

  // ——————————————— 拖拽:把文档移进 / 移出目录 ———————————————
  // 交互照资源管理器:拖一篇文档到某个目录上就移进去,拖到分组/部门/项目本身上就移出来。

  /** 正在被拖的那篇文档 */
  let dragging = $state<WikiView | null>(null);
  /** 当前高亮的落点 key(和 expanded 同一套 key 体系) */
  let dropTarget = $state<string | null>(null);

  /**
   * 这篇文档**能不能改**(= 能不能移动它)。`draggable` / `canAccept` / tooltip **三处共用**。
   *
   * ⚠️ 判据是 `!== false` 而不是直接取真值:`can_write` 是 2026-10-01 新加的下发字段,
   *    后端**没重启**时它整个是 `undefined`。直接当布尔用会变成
   *    「拖得起来(容错) + 落点全不亮(严格) + 每行都说只读(严格)」——
   *    用户读成「拖不动」,看着像 bug,其实是新旧后端不同步。
   *    写成 `!== false`:老后端 = 照旧可拖,新后端只有明确的 `false` 才拦。
   *    ⚠️ 这只是**过渡期容错**,真正的权限仍由后端裁决(`service.rs:488` 的 `update` 会再查一次)。
   *
   * ⚠️ 三处**必须**走这个函数。分开写就会出现「拖得起来、放不下去」这种最难查的组合。
   *
   * ⚠️⚠️ 返回值**不要**写成类型谓词(`x is T` 那种,看起来更优雅,会炸):
   *    模板里 `writable(doc) ? doc.title : \`${doc.title}…\`` 的 **else 分支**会被窄化成 `never`
   *    (doc 本来就是非空 `WikiView`,`!writable(doc)` ⇒ `never`)→
   *    `svelte-check` 报 `Property 'title' does not exist on type 'never'`。
   *    正确做法:`canAccept` 里写 `if (!doc || !writable(doc)) return false;` —— 用 `!doc` 自己窄化。
   *    ⚠️ 这个错 `warn-all.mjs` **看不出来**(它不做类型检查),只有 `svelte-check` 能发现。
   */
  function writable(doc: WikiView | null | undefined) {
    return !!doc && doc.can_write !== false;
  }

  /**
   * 正在拖的文档能不能落进这个 scope?
   *
   * 两个条件,**与后端 `update`(service.rs:488)完全一致**:
   *  1. 对该文档有 **Write** 权限 —— 拖拽也是「改这篇文档的 folder_id」,同样要写权限。
   *     `can_write` 由服务端算好随列表下发:除了创建者和超管,还有**用户级授权 /
   *     部门继承授权 / 项目角色**三条路径,前端算不出来,别在这里自己猜。
   *  2. 目标 scope 与文档一致 —— 个人文档不能拖进某个部门的目录。
   *     这一条后端**不查目录权限**只查 scope 相等;而 scope 既然相等,权限天然一致。
   *
   * 不满足就不亮落点(浏览器自己显示「禁止」光标),别让用户白拖一趟。
   */
  function canAccept(doc: WikiView | null, scope: string, scopeId: string | null) {
    // ⚠️ `!doc ||` 不能省:窄化要自己做,见 writable() 注释。
    if (!doc || !writable(doc)) return false;
    return doc.scope === scope && (doc.scope_id ?? null) === (scopeId ?? null);
  }

  function startDrag(doc: WikiView, e: DragEvent) {
    dragging = doc;
    // Firefox 不 setData 就不开始拖;`text/plain` 同时方便以后支持拖到编辑器里插链接
    e.dataTransfer?.setData('text/plain', doc.id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
  }

  function endDrag() {
    dragging = null;
    dropTarget = null;
  }

  /** 悬停在落点上:允许才 `preventDefault()`(否则光标自己显示「禁止」)。 */
  function allowDrop(key: string, scope: string, scopeId: string | null, e: DragEvent) {
    if (!canAccept(dragging, scope, scopeId)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
    dropTarget = key;
  }

  /**
   * 离开落点 → 撤掉高亮。没有这一步的话,悬停过某个合法落点再拖到空白处,
   * 那圈高亮会一直卡着(它只在 `dragend` / `drop` 时才清)。
   *
   * ⚠️ `relatedTarget` 的包含判断不能省:落点是 `<button>`,里面有 `<span>` 子元素,
   *    鼠标在按钮与它**自己的子元素**之间移动时浏览器同样会发 `dragleave` ——
   *    不判断就会一路闪。
   */
  function leaveDrop(key: string, e: DragEvent) {
    const to = e.relatedTarget as Node | null;
    if (to && (e.currentTarget as HTMLElement).contains(to)) return;
    if (dropTarget === key) dropTarget = null;
  }

  /**
   * 移动文档的**唯一出口**(拖放落点 `dropOn` 调它)。
   * 请求、展开落点、提示文案只写一份 —— 以后再加别的移动入口也走这里,别另起一套。
   *
   * ⚠️ 原地移动要提前 return:发一次必然无变化的请求,还要多一次整树重算。
   */
  async function applyMove(doc: WikiView, folderId: string | null) {
    if ((doc.folder_id ?? null) === folderId) return;
    try {
      await wikiTree.moveDoc(doc.id, folderId);
      // 展开落点,让刚移过去的文档一眼可见(移出目录时落点就是它所属的分组/部门/项目)
      expandParentOf(doc.scope, doc.scope_id, folderId);
      toast.success(folderId ? '已移入目录' : '已移出目录');
    } catch (err) {
      toastErr(err, '移动失败');
    }
  }

  /**
   * 落点。`folderId = null` 表示落在分组 / 部门 / 项目**本身**上 → 移出目录。
   * ⚠️ 必须在清 `dragging` **之前**把文档取出来 —— 清了就不知道拖的是谁了。
   */
  async function dropOn(scope: string, scopeId: string | null, folderId: string | null, e: DragEvent) {
    e.preventDefault();
    const doc = dragging;
    endDrag();
    if (!canAccept(doc, scope, scopeId) || !doc) return;
    await applyMove(doc, folderId);
  }

  // 文档行的 ⋯ 菜单 2026-10-01 撤掉了(用户:「dropdown选项是移出目录?这也很奇怪,
  // 先去掉,文档的移动直接拖动」)。**文档的移动只剩拖拽这一条路** —— 资源管理器的做法。
  // `applyMove` 留着:它仍是拖放落点的唯一出口。
</script>

{#snippet docItem(doc: WikiView, depth: number)}
  <!-- 文档行 2026-10-02 起**有**右侧操作区了(只有一个 🗑,按写权限显示),
       所以套上 `.tree-row-wrap` —— 缩进改由 wrap 提供,按钮自己只留 14px 的「箭头位」。
       ⚠️ 两段加起来必须仍等于原来的 `calc(8px + depth*14px + 14px)`,否则文字左边缘会挪:
            wrap  `calc(8px + var(--depth)*14px)`   ← 与目录行 / 部门行 / 项目行同一套
            按钮  `14px`
          实测 `.doc-title` 左边缘:外层散文档 **50**、目录内文档 **64**。改完必须复量。
       `draggable` 按写权限开关:改不动的文档连拖都拖不起来,比拖到一半被拒清楚得多。
       ⚠️ 判据**只能**用 `writable()`(见上),别在这里自己判 `can_write` ——
          tooltip / draggable / canAccept / 🗑 四处不一致会出现「拖得起来、放不下去」这类矛盾。 -->
  <div class="tree-row-wrap doc-wrap" class:active={doc.id === currentWikiId} style:--depth={depth}>
    <button
      class="tree-doc"
      class:active={doc.id === currentWikiId}
      class:dragging={dragging?.id === doc.id}
      onclick={() => openDoc(doc)}
      title={writable(doc) ? doc.title : `${doc.title}（只读，不能移动）`}
      draggable={writable(doc)}
      ondragstart={(e) => startDrag(doc, e)}
      ondragend={endDrag}
    >
      <span class="doc-title">{doc.title}</span>
    </button>
    {#if writable(doc)}
      <!-- 删除文档。与目录行的 🗑 同一套 `icon-btn danger`。
           ⚠️ 这里**只有** 🗑:文档的移动是拖拽(用户 2026-10-01「文档的移动直接拖动」),
              重命名是编辑器顶部那个大标题框 —— 别把这两个也塞进来。 -->
      <div class="row-actions">
        <button
          class="icon-btn danger"
          type="button"
          onclick={(e) => { e.stopPropagation(); emitDeleteDoc(doc); }}
          title="删除文档"
          aria-label="删除文档"
        ><Icon name="trash" size={14} /></button>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet chevron(open: boolean)}
  <!-- 折叠箭头。⚠️ 2026-10-02 之前是**文字字形** `›`（font-size 12px）—— 那是个「单右引号」，
       本身又小又细、还贴着字顶，用户原话「很小很怪」。改成 SVG：尺寸固定、视觉居中、粗细可控。
       展开时旋转 90°（沿用原来的 `class:open`）。

       ⚠️ 顺带修了两个 bug：目录行 / 项目行的箭头原本写的是 `class:open`（**恒为真**），
       所以收起的目录、收起的项目，箭头照样朝下 —— 从不反映状态。现在都传真实状态。 -->
  <svg
    class="chevron"
    class:open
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
{/snippet}

{#snippet menuItem({ action }: { action: { value: string; label?: string; danger?: boolean } })}
  <!-- 目录行 ⋮ 菜单的菜单项内容:图标 + 文字。
       ⚠️ 图标**不写死颜色** —— 非危险项走 `.menu-glyph` 的 muted,危险项由 `.am-item.danger`
          的红色继承下来(那半段选择器在 ActionMenu 里,本页用 `:global()` 补一条)。 -->
  <span class="menu-glyph">
    {#if action.value === 'create-doc'}<Icon name="plus" size={14} />
    {:else if action.value === 'perms'}<Icon name="key" size={14} />
    {:else if action.value === 'rename'}<Icon name="pencil" size={14} />
    {:else}<Icon name="trash" size={14} />{/if}
  </span>
  <span>{action.label}</span>
{/snippet}

{#snippet folderNode(folder: WikiFolderView, docs: WikiView[], depth: number)}
  <!-- ⚠️ 目录是**纯容器,扁平一层,不能嵌套** —— 后端 `folders.rs` 开头原话就是
       「目录是纯容器,扁平一层不嵌套」,前后端建目录的入参都没有 parent_id。
       所以这里**只渲染文档、不渲染子目录**,别给它加递归。
       部门 / 项目下的结构就是:目录(一层) + 平铺的散文档(资源管理器排法:目录在前、散文件在后)。 -->
  {@const key = folderKey(folder.id)}
  {@const open = expanded.has(key)}
  <div class="tree-group">
    <!-- ⚠️ 落点高亮(`drop-into`)画在 **wrap** 上而不是 tree-row 上:`.row-actions`
         是 wrap 的兄弟子项,画在 tree-row 上时右侧三个图标盖不到(用户反馈过)。 -->
    <div class="tree-row-wrap" style:--depth={depth} class:drop-into={dropTarget === key}>
      <button
        class="tree-row folder-row"
        title={folder.name}
        onclick={() => toggle(key)}
        ondragover={(e) => allowDrop(key, folder.scope, folder.scope_id, e)}
        ondragleave={(e) => leaveDrop(key, e)}
        ondrop={(e) => dropOn(folder.scope, folder.scope_id, folder.id, e)}
      >
        {@render chevron(open)}
        <span class="folder-icon"><Icon name="folder" size={14} /></span>
        <span class="node-label">{folder.name}</span>
        {#if docs.length > 0}<span class="count">{docs.length}</span>{/if}
      </button>
      <div class="row-actions">
        <!-- 目录行的操作 2026-10-08 起**收进一个 ⋮ 菜单**。此前是 4 个并排的 `.icon-btn`
             (新建文档 / 目录权限 / 重命名 / 删除) —— 用户反馈「操作按钮越来越多了」。
             用仓库既有的 `ActionMenu`(任务列表 / 看板 / 时间线同一套),不另造组件。
             ⚠️ 菜单项**保留图标 + 文字**:只给文字看不出哪个是破坏性操作;删除项走
                `danger: true`(红字 + 12% 红底,与 `.icon-btn.danger:hover` 同一套配色)。
             ⚠️ 「目录权限」仍按 `canManageFolderGrants` **条件进菜单**(不是 disabled)——
                与后端 `folders::require_folder_grant_manager` 对齐,管不了的目录不显示这一项。
             ⚠️ 触发按钮是 `.row-actions` 的子项、与 `.tree-row` 是**兄弟**,所以不需要
                `stopPropagation`(旧代码里那几句是为了防冒泡到行按钮,现在没这层关系了)。
             ⚠️ 菜单项的图标见 `menuItem` snippet;`.am-panel` 是 `.row-actions` 的 DOM 后代,
                展开时得靠下面那条 `:has()` 规则保住「可见 + 可点」。 -->
        <ActionMenu
          actions={[
            { value: 'create-doc', label: '新建文档' },
            ...(canManageFolderGrants(folder) ? [{ value: 'perms', label: '目录权限' }] : []),
            { value: 'rename', label: '重命名' },
            { value: 'delete', label: '删除', danger: true }
          ]}
          panelWidth={148}
          ariaLabel={`「${folder.name}」的操作`}
          action={menuItem}
          onselect={(value) => {
            if (value === 'create-doc') emitCreateDoc(folder.scope, folder.scope_id, folder.id);
            else if (value === 'perms') emitFolderPerms(folder);
            else if (value === 'rename') emitRenameFolder(folder);
            else if (value === 'delete') emitDeleteFolder(folder);
          }}
        />
      </div>
    </div>
    {#if open}
      <!-- ⚠️ 缩进是 **depth + 2**，不是 +1。
           `folderNode` 收到的 `depth` 是**目录行自己**的层级；文档要再深一层才是它的子项。
           +1 会让目录内文档和外层散文档（scopeGroup 里也是 depth+2）落在**同一条线**上 ——
           用户 2026-10-02 原话「目录下展开，里面的文档竟然和外层文档一样的缩进，层级不清晰」。
           +2 后的**实测**阶梯（`.doc-title` / `.node-label` 的左边缘，见复刻页 build_round14.py）：
             组行标签 36 → 外层散文档 50（＝目录行 📁 图标 50）→ **目录内文档 64**
           （目录行自己的**标签**在 70 —— 它在 chevron 之后还多一个 folder 图标；
             2026-10-02 图标换成固定 14px 的 SVG 前是 72，emoji 字形比 SVG 宽 2px）
             目录内文档落在 64，比外层散文档深一级，这正是要的效果。别再改回 +1。） -->
      {#each docs as doc (doc.id)}
        {@render docItem(doc, depth + 2)}
      {:else}
        <p class="tree-empty" style:--depth={depth + 2}>空目录</p>
      {/each}
    {/if}
  </div>
{/snippet}

{#snippet scopeGroup(
  depth: number,
  label: string,
  scope: string,
  scope_id: string | null,
  docs: WikiView[],
  folders: WikiFolderView[]
)}
  {@const grouped = groupByFolder(docs, folders)}
  <div class="tree-group">
    <div class="tree-row-wrap" style:--depth={depth} class:drop-into={dropTarget === `scope:${scope}:${scope_id ?? 'null'}`}>
      <button
        class="tree-row"
        title={label}
        onclick={() => toggle(`scope:${scope}:${scope_id ?? 'null'}`)}
        ondragover={(e) => allowDrop(`scope:${scope}:${scope_id ?? 'null'}`, scope, scope_id, e)}
        ondragleave={(e) => leaveDrop(`scope:${scope}:${scope_id ?? 'null'}`, e)}
        ondrop={(e) => dropOn(scope, scope_id, null, e)}
      >
        {@render chevron(expanded.has(`scope:${scope}:${scope_id ?? 'null'}`))}
        <span class="node-label">{label}</span>
        {#if docs.length > 0}<span class="count">{docs.length}</span>{/if}
      </button>
      <div class="row-actions">
        <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateFolder(scope, scope_id); }} title="新建目录"><Icon name="folder" size={14} /></button>
        <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateDoc(scope, scope_id, null); }} title="新建文档"><Icon name="plus" size={14} /></button>
      </div>
    </div>
    {#if expanded.has(`scope:${scope}:${scope_id ?? 'null'}`)}
      {#each folders as folder (folder.id)}
        {@const fDocs = grouped.byFolder[folder.id] ?? []}
        {@render folderNode(folder, fDocs, depth + 1)}
      {/each}
      <!-- 散文档平铺在分组下(资源管理器排法:目录在前、散文件在后)。
           ⚠️ 2026-10-01 去掉的那一层「未分类」别再包回来:它只要**有散文档**就渲染
           (不要求有目录),于是「分组 → 未分类 → 文档」白白多一层,还默认收起 ——
           用户原话「有一个叫未分类的折叠菜单,很奇怪啊」。
           ⚠️ 缩进用 **depth + 2** 不是 +1:docItem 的文字左边缘 = 8 + depth*14 + 14,
              +1 会落在 36,和**分组标签**(如「个人文档」,也在 36)齐平,看着像分组的
              兄弟;+2 落在 50,正好和目录行的 📁 图标(50)一条线。
              这也让散文档的 x 坐标与改前完全一致(原来在「未分类」里就是 +2)。
              ⚠️ 2026-10-02 起**目录内文档**在 64(folderNode 也用 depth+2)—— 散文档**不要**
                 跟着挪,它和目录行是同一层的兄弟,就该停在 50。 -->
      {#each grouped.uncategorized as doc (doc.id)}
        {@render docItem(doc, depth + 2)}
      {/each}
      {#if folders.length === 0 && grouped.uncategorized.length === 0}
        <p class="tree-empty" style:--depth={depth + 1}>暂无文档 · 点右侧 ＋ 新建</p>
      {/if}
    {/if}
  </div>
{/snippet}

{#snippet builtinGroup(docs: WikiView[])}
  <!-- 内置只读内容（产品使用手册）：与「个人文档」**平级**单独成组。
       ⚠️ 这里**不渲染那个目录行**：目录行和这一组表达的是同一件事，渲染出来会多一层
          （组「使用手册」→ 目录「产品使用手册」→ 11 篇，两行说的是一个东西）。11 篇直接平铺在组下。
          组名用固定文案「使用手册」而**不是**目录名，见上面 `builtinLabel` 的注释。
       ⚠️ **刻意不做拖放落点**：手册是只读的，往里拖用户文档没有意义；而且目录行不在这里
          渲染，真拖进去会落进一个「界面上不存在的目录」里 —— 反而让那篇文档从侧栏消失
          （WikiTreeNav 按 folder_id 分组，找不到目录节点的文档不会渲染）。
       ⚠️ 刻意**不给** ＋/✏️/🗑：这是随二进制发布的内容，不该在侧栏被改被删。
          （顺带的副作用：手册目录那一行的 ✏️/🗑 也一起从侧栏消失了。而 `folders.rs` 的
           rename / delete **没有内置保护** —— 所以那个「界面上改得掉、删得掉」的口子被堵住了，
           但**接口层仍然敞着**，只是从界面点不到了。） -->
  {@const key = 'builtin:manual'}
  {@const open = expanded.has(key)}
  <div class="tree-group">
    <div class="tree-row-wrap" style:--depth={0}>
      <button class="tree-row" onclick={() => toggle(key)}>
        {@render chevron(open)}
        <span class="node-label">{builtinLabel}</span>
        {#if docs.length > 0}<span class="count">{docs.length}</span>{/if}
      </button>
    </div>
    {#if open}
      <!-- 缩进与 scopeGroup 的散文档一致（depth 0 → 2），视觉上与「个人文档」下的文档同一条线 -->
      {#each docs as doc (doc.id)}
        {@render docItem(doc, 2)}
      {/each}
    {/if}
  </div>
{/snippet}

{#snippet deptNode(dept: DepartmentView, depth: number)}
  {@const deptKey = `dept:${dept.id}`}
  {@const deptOpen = expanded.has(deptKey)}
  {@const deptDocs = wikiTree.deptDocs[dept.id] ?? []}
  {@const deptFolders = wikiTree.getFolders('department', dept.id)}
  {@const children = childDepts(dept.id)}
  {@const grouped = groupByFolder(deptDocs, deptFolders)}
  <div class="tree-group">
    <div class="tree-row-wrap" style:--depth={depth} class:drop-into={dropTarget === deptKey}>
      <button
        class="tree-row"
        title={dept.name}
        onclick={() => toggle(deptKey)}
        ondragover={(e) => allowDrop(deptKey, 'department', dept.id, e)}
        ondragleave={(e) => leaveDrop(deptKey, e)}
        ondrop={(e) => dropOn('department', dept.id, null, e)}
      >
        {@render chevron(deptOpen)}
        <span class="node-label">{dept.name}</span>
        {#if deptDocs.length > 0}<span class="count">{deptDocs.length}</span>{/if}
      </button>
      {#if wikiTree.canWriteDept(dept.id)}
        <div class="row-actions">
          <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateFolder('department', dept.id); }} title="新建目录"><Icon name="folder" size={14} /></button>
          <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateDoc('department', dept.id, null); }} title="新建文档"><Icon name="plus" size={14} /></button>
        </div>
      {/if}
    </div>
    {#if deptOpen}
      {#each deptFolders as folder (folder.id)}
        {@const fDocs = grouped.byFolder[folder.id] ?? []}
        {@render folderNode(folder, fDocs, depth + 1)}
      {/each}
      <!-- 散文档平铺在部门下,缩进与理由同 scopeGroup(用 depth + 2) -->
      {#each grouped.uncategorized as doc (doc.id)}
        {@render docItem(doc, depth + 2)}
      {/each}
      {#each children as child (child.id)}
        {@render deptNode(child, depth + 1)}
      {/each}
      {#if deptDocs.length === 0 && children.length === 0 && deptFolders.length === 0}
        <!-- ⚠️ 部门现在是**全公司**的 ⇒ 非成员也会看到空部门，而他们没有 ＋ 按钮。
             提示语跟着写权限走，别让「点右侧 ＋ 新建」出现在没有 ＋ 的地方。 -->
        <p class="tree-empty" style:--depth={depth + 1}>
          {wikiTree.canWriteDept(dept.id) ? '暂无文档 · 点右侧 ＋ 新建' : '暂无文档'}
        </p>
      {/if}
    {/if}
  </div>
{/snippet}

<div class="wiki-tree-nav">
  <div class="tree-tabs" role="tablist">
    <button class="tab" class:active={tab === 'org'} role="tab" aria-selected={tab === 'org'} onclick={() => (tab = 'org')}>组织</button>
    <button class="tab" class:active={tab === 'project'} role="tab" aria-selected={tab === 'project'} onclick={() => (tab = 'project')}>项目</button>
  </div>

  <div class="tree-body">
    {#if wikiTree.loading && !wikiTree.loaded}
      <p class="tree-hint">加载中…</p>
    {:else if tab === 'org'}
      <!-- 内置只读内容（产品使用手册）：与「个人文档」平级，按用户要求放在**最上面**。
           顺序即「谁在上」——`builtinGroup` 渲染在 `个人文档` 之前。 -->
      {#if wikiTree.builtinDocs.length > 0}
        {@render builtinGroup(wikiTree.builtinDocs)}
      {/if}

      <!-- 个人文档分组：目录用 `personalFolders`（已把手册那个目录摘出去），
           否则「个人文档」下会再出现一次「产品使用手册」目录行（手册目录在 global 目录列表里）。 -->
      {@render scopeGroup(0, '个人文档', 'global', null, wikiTree.personalDocs, personalFolders)}

      <!-- 部门树 -->
      {#each rootDepts as dept (dept.id)}
        {@render deptNode(dept, 0)}
      {/each}
    {:else}
      <!-- 项目 tab -->
      {#each wikiTree.projects as proj (proj.id)}
        {@const key = `proj:${proj.id}`}
        {@const open = expanded.has(key)}
        {@const docs = wikiTree.projectDocs[proj.id]}
        {@const folders = wikiTree.getFolders('project', proj.id)}
        <div class="tree-group">
          <div class="tree-row-wrap" style:--depth={0} class:drop-into={dropTarget === key}>
            <button
              class="tree-row"
              title={proj.name}
              onclick={() => toggleProject(proj.id)}
              ondragover={(e) => allowDrop(key, 'project', proj.id, e)}
              ondragleave={(e) => leaveDrop(key, e)}
              ondrop={(e) => dropOn('project', proj.id, null, e)}
            >
              {@render chevron(open)}
              <span class="node-label">{proj.name}</span>
            </button>
            <!-- 和分组行/部门行统一:hover 就出 ＋/📁,不再要求项目已经展开。
                 点下去会先展开(见 `expandParentOf`),项目文档则由 `WikiTreeActions`
                 那边 `loadProjectDocs()` 补上,所以「在收起的项目上直接新建」也能落进树里。 -->
            <div class="row-actions">
              <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateFolder('project', proj.id); }} title="新建目录"><Icon name="folder" size={14} /></button>
              <button class="icon-btn" onclick={(e) => { e.stopPropagation(); emitCreateDoc('project', proj.id, null); }} title="新建文档"><Icon name="plus" size={14} /></button>
            </div>
          </div>
          {#if open}
            {#if docs === undefined}
              <p class="tree-empty" style:--depth={1}>加载中…</p>
            {:else}
              {@const grouped = groupByFolder(docs, folders)}
              {#each folders as folder (folder.id)}
                {@const fDocs = grouped.byFolder[folder.id] ?? []}
                {@render folderNode(folder, fDocs, 1)}
              {/each}
              <!-- 散文档平铺在项目下,缩进理由同 scopeGroup(目录在 1,散文档在 2) -->
              {#each grouped.uncategorized as doc (doc.id)}
                {@render docItem(doc, 2)}
              {/each}
              {#if docs.length === 0 && folders.length === 0}
                <p class="tree-empty" style:--depth={1}>暂无文档 · 点右侧 ＋ 新建</p>
              {/if}
            {/if}
          {/if}
        </div>
      {:else}
        <p class="tree-hint">还没有项目</p>
      {/each}
    {/if}
  </div>
</div>

<style>
  /* min-width: 0:column flex item 的交叉轴自动最小尺寸 = 内容 min-content,
     不置 0 时长目录名会把它撑出 .sidebar-nav(出现横向滚动/撑宽侧栏)。 */
  .wiki-tree-nav { display: flex; flex-direction: column; min-height: 0; min-width: 0; flex: 1; }
  .tree-tabs {
    display: flex; gap: 2px; margin: 12px 8px 8px; padding: 2px;
    border-radius: var(--radius-md);
    background: var(--color-surface-sunken, var(--color-hover));
  }
  .tab {
    flex: 1; padding: 5px 0; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); font: inherit; font-size: 12px; cursor: pointer;
  }
  .tab:hover { color: var(--color-text); }
  .tab.active { background: var(--color-surface); color: var(--color-text); font-weight: 600; box-shadow: 0 1px 2px rgba(0,0,0,0.08); }
  .tree-body { overflow-y: auto; flex: 1; min-height: 0; }
  .tree-hint { margin: 12px; color: var(--color-text-muted); font-size: 12px; }

  .tree-row-wrap {
    position: relative;
    display: flex; align-items: stretch; width: 100%;
    padding-left: calc(8px + var(--depth, 0) * 14px);
    border-radius: var(--radius-md);
    transition: background-color var(--transition-fast);
  }
  /* ⚠️ 高亮必须画在 **wrap** 上,不能画在 `.tree-row` 上 ——
     `.row-actions` 是 wrap 的**兄弟**子项(不是 tree-row 的子节点),
     画在 tree-row 上时右侧那两三个图标**盖不到**,整行看着像被切掉一截
     (用户原话:「他的选中状态没有包含两个icon」)。2026-10-01 修的。 */
  .tree-row-wrap:hover { background: var(--color-hover); }
  /* min-width: 0:与 .tree-doc 同理 —— .tree-row 是 wrap 的 flex item,
     不置 0 时 min-width:auto(=min-content) 让长目录/项目名把整行撑出侧栏,
     .node-label 的省略号也不生效(2026-10-18 用户实测目录名撑宽侧栏)。 */
  .tree-row-wrap .tree-row { flex: 1; min-width: 0; }
  /* ⚠️⚠️ 隐藏时必须 `pointer-events: none`。只写 `opacity: 0` 的话按钮**看不见但点得到** ——
     用户点行右端(本意是选中这一行)会直接命中 ✎ / 🗑,🗑 更是破坏性操作。
     2026-10-02 加文档行 🗑 时发现这个洞,目录行一直也中招,一并收口。
     另加 `:focus-within`:键盘 Tab 进来时得能看见焦点,否则等于键盘用户摸黑操作。 */
  .row-actions {
    display: flex; gap: 2px; align-items: center; padding-right: 4px;
    opacity: 0; pointer-events: none; transition: opacity var(--transition-fast);
  }
  .tree-row-wrap:hover .row-actions,
  .tree-row-wrap:focus-within .row-actions { opacity: 1; pointer-events: auto; }
  /* ⚠️⚠️ 菜单展开时必须保持操作区「可见 + 可点」。`.am-panel` 是 `.row-actions` 的
     **DOM 后代**(它只是 `position: fixed`,DOM 位置没变),所以祖先的 `opacity: 0` /
     `pointer-events: none` 会连面板一起影响 —— 鼠标从 ⋮ 移到面板上时那一行已经不在
     `:hover`,菜单会当场消失、而且点不动。
     `:focus-within` 通常已经兜住(Chrome 点按钮会聚焦,面板也是 wrap 的后代),但
     **Safari 点按钮默认不聚焦**,所以再按 `.am-trigger.open` 显式补一条。 */
  .tree-row-wrap:has(:global(.am-trigger.open)) .row-actions { opacity: 1; pointer-events: auto; }
  .icon-btn {
    display: flex; align-items: center; justify-content: center;
    width: 22px; height: 22px; padding: 0;
    border: 0; border-radius: 4px; background: transparent;
    color: var(--color-text-muted); font-size: 13px; cursor: pointer;
  }
  .icon-btn:hover { background: var(--color-hover); color: var(--color-text); }
  /* 删除类图标:hover 用危险色 —— 与全局 .btn-danger / .text-button.danger 同一套(红字 + 8% 红底) */
  .icon-btn.danger:hover { color: var(--color-danger); background: rgba(235, 87, 87, 0.08); }
  /* 目录行 ⋮ 的触发按钮:`ActionMenu` 写死 28×28,这里收回 22×22 与 `.icon-btn` 同档 ——
     否则它比同一行的图标大一圈,`.row-actions` 的高度也跟着变(wrap 取最高子项)。
     ⚠️ 必须写 `:global()`:`.am-trigger` / `.am-dots` 长在子组件里,不加会被当死 CSS 整条剪掉。 */
  .row-actions :global(.am-trigger) { width: 22px; height: 22px; }
  .row-actions :global(.am-dots) { width: 14px; height: 14px; }
  /* 菜单项里的图标:非危险项 muted;危险项跟着 `.am-item.danger` 的红字走。
     ⚠️ `.am-item` 是 ActionMenu 的类,所以那半段要 `:global()`。 */
  .menu-glyph { display: inline-flex; align-items: center; margin-right: 8px; color: var(--color-text-muted); }
  :global(.am-item.danger) .menu-glyph { color: var(--color-danger); }

  .tree-row {
    display: flex; align-items: center; gap: 6px; width: 100%;
    padding: 6px 8px;
    border: 0; background: transparent; color: var(--color-text-secondary);
    font: inherit; font-size: 13px; text-align: left; cursor: pointer; border-radius: var(--radius-md);
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  /* 背景归 wrap 了,这里只管文字颜色 —— 两边都画会在 wrap 的底上再叠一个圆角块 */
  .tree-row:hover { color: var(--color-text); }
  /* 14×14 的 SVG（见 `chevron` snippet）。原来的 `font-size: 12px` 是给文字字形 `›` 用的，
     现在没有文字了；`width` 必须固定，否则行与行之间缩进会跟着字形宽度飘。 */
  .chevron { flex: none; width: 14px; height: 14px; color: var(--color-text-muted); transition: transform 0.15s; }
  .chevron.open { transform: rotate(90deg); }
  /* 目录图标：原来是一个 emoji 字形（`📁`），字号决定宽度、且**不吃 `color`**（彩色 emoji
   无视 CSS 颜色，只有悬停底色生效）。改成固定 14px 的 SVG 后宽度是确定的，
   所以下面「缩进阶梯」里目录行标签的左边缘可能比 emoji 时代挪 1~2px —— 实测为准。 */
  .folder-icon { flex: none; display: flex; align-items: center; color: var(--color-text-muted); }
  .node-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .count { flex: none; font-size: 11px; color: var(--color-text-muted); background: var(--color-hover); padding: 0 6px; border-radius: 8px; }

  /* 文档行 2026-10-02 起套在 `.tree-row-wrap` 里(为了右侧的 🗑),缩进拆成两段:
       wrap 给 `8 + depth*14`(与目录/部门/项目行**同一套**),这里只留 14px 的「箭头位」。
     ⚠️ 总和必须等于从前的 `calc(8px + depth*14px + 14px)`;`flex: 1; min-width: 0`
        是为了让 `.doc-title` 的省略号生效(不然长标题会把 🗑 挤出侧栏)。
     实测 `.doc-title` 左边缘:外层散文档 50、目录内文档 64。改完必须复量。 */
  .tree-doc {
    display: flex; align-items: center; flex: 1; min-width: 0;
    padding: 5px 8px 5px 14px;
    border: 0; background: transparent; color: var(--color-text-secondary);
    font: inherit; font-size: 13px; text-align: left; cursor: pointer; border-radius: var(--radius-md);
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  /* ⚠️⚠️ 背景一律画在 **wrap** 上,按钮只改文字颜色 —— 与上面 `.tree-row` 同一条规矩。
     两边都画会叠成两层半透明:实测 hover 时 `btnBg` 与 `wrapBg` **都是** `rgba(255,255,255,.05)`,
     合成后按钮那一块约 9.75%、外圈只有 5%,肉眼就是「亮底上又压了个更亮的圆角块」
     (`shots/doc-row-hover-zoom.png` 可见那道台阶)。2026-10-02 加 🗑 时踩到,当天修。 */
  .tree-doc:hover { color: var(--color-text); }
  .tree-doc.active { color: var(--color-text); font-weight: 600; }
  /* 当前打开的文档:高亮也画在 wrap 上,整行(含缩进与 🗑)一起亮。
     ⚠️ 位置必须在 `.tree-row-wrap:hover` **之后** —— specificity 同为 (0,2,0),靠源码顺序决胜。 */
  .doc-wrap.active { background: var(--color-hover); }
  /* 拖拽:被拖的那条淡出,落点用主色描一圈(与全局主色令牌同一套) */
  .tree-doc.dragging { opacity: 0.4; }
  /* 拖拽落点:和 hover 一样画在 wrap 上,整行(含右侧图标)一起亮 */
  .tree-row-wrap.drop-into {
    background: var(--color-primary-soft);
    box-shadow: inset 0 0 0 1px var(--color-primary);
  }
  .tree-row-wrap.drop-into .tree-row { color: var(--color-text); }
  .doc-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tree-empty {
    margin: 2px 0; padding: 3px 8px 3px calc(8px + var(--depth, 0) * 14px + 14px);
    color: var(--color-text-muted); font-size: 12px;
  }
</style>
