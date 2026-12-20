import {
  listWikis,
  listWikiFolders,
  createWikiFolder,
  renameWikiFolder,
  deleteWikiFolder,
  deleteWiki,
  updateWiki,
  type WikiView,
  type WikiFolderView,
  type CreateWikiFolderInput,
} from '$lib/api/wikis';
import { getOrgTree, listMineDepartments } from '$lib/api/departments';
import { listAllProjects } from '$lib/api/projects';
import type { DepartmentView, ProjectView } from '$lib/api/types';
import { meStore } from '$lib/features/auth/me.svelte';

/**
 * 知识库侧边栏共享 store:/wiki 布局挂载时加载,
 * 列表页/编辑器页创建或删除文档后调 reloadDocs() 刷新树。
 *
 * 文档归属三种:
 *  - global(个人): 挂在「个人文档」分组下
 *  - department:  挂在组织树对应部门节点下
 *  - project:     挂在项目树对应项目节点下(展开时懒加载)
 *
 * ⚠️ global 这一趟里还混着**内置只读手册**(它的 scope 也是 global),所以 store 里
 *    另有一个 `builtinDocs` 桶 —— 侧栏把手册单独成组、与「个人文档」平级。
 *    判据是服务端的 `is_builtin`(= `wikis.builtin_key` 非空),**不是** scope。
 *
 * 每种 scope 下可以有多个目录(wiki_folders),
 * 目录扁平一层,不嵌套。目录下的文档通过 wiki.folder_id 关联。
 * folder_id = null 的散文档与目录**同层平铺**(不再有「未分类」那一层)。
 *
 * ⚠️ 2026-10-01:「核心数据」与「目录」分成两趟拉,不再挤进同一个 Promise.all。
 *    之前目录接口一挂(后端当时压根没有 /wiki/folders 这条路由,两个 404),
 *    整个 Promise.all 直接 reject → departments / projects / docs 全部保持空值,
 *    整棵侧栏树都空了。一个接口挂掉不该让整棵树陪葬。
 */

export type ScopeKey = string;

function makeKey(scope: string, scope_id: string | null): ScopeKey {
  return scope + ':' + (scope_id ?? 'null');
}

class WikiTreeStore {
  departments = $state<DepartmentView[]>([]);
  projects = $state<ProjectView[]>([]);
  personalDocs = $state<WikiView[]>([]);
  /**
   * **随二进制内置的只读内容**（产品使用手册）。
   *
   * 为什么单独一个桶：手册的 `scope` 是 `global`（和「个人文档」同一个 scope），
   * 只按 scope 分桶会把它算成用户的个人文档（侧栏挂在「个人文档」分组下、
   * 「个人文档」徽章也把它数进去）。侧栏据此把它**单独成组**，与「个人文档」平级。
   */
  builtinDocs = $state<WikiView[]>([]);
  /** key: 部门 id */
  deptDocs = $state<Record<string, WikiView[]>>({});
  /** key: 项目 id;懒加载,未加载的项目没有对应 key */
  projectDocs = $state<Record<string, WikiView[]>>({});
  /** 记录已加载过的项目,避免重复请求 */
  private loadedProjects = new Set<string>();

  /** 目录列表,按 scope:scope_id 分组 */
  folders = $state<Record<ScopeKey, WikiFolderView[]>>({});

  /** 我**直接所属**的部门 id。只有这些部门下能建目录/文档(子孙部门只读) */
  myDeptIds = $state<Set<string>>(new Set());

  loading = $state(true);
  loaded = $state(false);

  /**
   * **当前在编辑器里打开的文档**(编辑器页写、`WikiTreeNav` 读)。
   * 侧栏据此把树**自动展开到它** —— 否则刷新页面 / 直接打开一个 /wiki/{id} 链接时,
   * 如果那篇文档在某个收起的部门、目录或项目里,侧栏里根本看不到它。
   *
   * 为什么由编辑器页「推」而不是侧栏自己「拉」:编辑器页本来就已经 `getWiki(id)`
   * 拿到了完整的 `WikiDetailView`(含 scope / scope_id / folder_id),再问一次服务端
   * 纯属浪费;而且侧栏**拿不到**「这篇文档属于哪个项目」—— 项目文档是懒加载的,
   * 没展开过的项目桶里没有它。
   *
   * ⚠️ 带 `is_builtin`:内置手册(产品使用手册)的 `scope` 也是 `global`,但它在侧栏挂在
   *    单独的 `builtin:manual` 组下(不在「个人文档」里)。只按 scope 展开会把用户送到
   *    一个**不含这篇文档**的分组里 —— 点开手册却看不见它在树上高亮。见 `WikiTreeNav.revealDoc`。
   */
  activeDoc = $state<{
    scope: string;
    scope_id: string | null;
    folder_id: string | null;
    is_builtin: boolean;
  } | null>(null);

  /** 由编辑器页调用;传 `null` 表示「当前没有打开的文档」。 */
  setActiveDoc(
    doc: { scope: string; scope_id: string | null; folder_id: string | null; is_builtin: boolean } | null
  ) {
    const next = doc
      ? {
          scope: doc.scope,
          scope_id: doc.scope_id ?? null,
          folder_id: doc.folder_id ?? null,
          is_builtin: doc.is_builtin,
        }
      : null;
    const cur = this.activeDoc;
    // ⚠️ 按**值**去重,别每次都写一个新对象:
    //    编辑器页那个 $effect 会随 `wiki` 的**任何**变动重跑(自动保存、改可见性、打里程碑……),
    //    每次都写 → 侧栏的 $effect 每次都重跑 → 用户刚手动收起的节点会被重新展开。
    if (cur && next && cur.scope === next.scope && cur.scope_id === next.scope_id
        && cur.folder_id === next.folder_id && cur.is_builtin === next.is_builtin) {
      return;
    }
    if (!cur && !next) return;
    this.activeDoc = next;
  }

  async loadAll() {
    this.loading = true;
    try {
      await this.reloadCore();
      this.loaded = true;
    } catch (e) {
      // 骨架都拉不到:树只能是空的,但要让原因可见,别再静默
      console.error('[wikiTree] 知识库树加载失败', e);
    } finally {
      this.loading = false;
    }
    await this.reloadFolders();
    await this.reloadMyDepts();
  }

  /** 列表页/编辑器页变更文档后刷新(项目文档缓存一并失效,重新懒加载) */
  async reloadDocs() {
    // 记下哪些项目已经展开过,刷完照着重新拉 —— 否则清空 projectDocs 之后
    // 那些已经展开的节点会永远停在「加载中…」(toggleProject 不会为已展开的节点再拉一次)
    const wasLoaded = [...this.loadedProjects];
    try {
      await this.reloadCore();
    } catch (e) {
      console.error('[wikiTree] 刷新知识库树失败', e);
    }
    this.loadedProjects.clear();
    this.projectDocs = {};
    this.folders = {};
    await this.reloadFolders();
    await this.reloadMyDepts();
    await Promise.all(wasLoaded.map((id) => this.loadProjectDocs(id)));
  }

  /** 部门 / 项目 / 个人文档 / 部门文档。失败会抛,由调用方决定怎么处理。 */
  private async reloadCore() {
    // 侧栏项目树要列出**所有**未归档项目(超过一页的项目会整个消失)。
    // 原来传 200 也是错的 —— 后端 page_size 上限 100，200 会被夹到 100。
    // ⚠️ 部门取 **`org-tree`（全公司，任何登录用户可调）**，不是 `listDepartments()`。
    //    后者对非超管只返回「我所属部门 + 它的下级」⇒ 我的**上级**部门、以及别的部门
    //    在侧栏整枝不显示（用户 2026-10-08 报：「组织 tab 下每个人看到的组织架构不全」）。
    //    组织架构本来就是全员可见的（同日拍板），只有里面的**文档**按部门权限过滤。
    //    ⚠️ `org-tree` 只返回活跃部门（后端 `DeletedAt.is_null()`），不必再滤 `deleted_at`。
    const [treeRes, projList, personalRes, deptWikiRes] = await Promise.all([
      getOrgTree(),
      listAllProjects(),
      listWikis('global'),
      listWikis('department'),
    ]);
    this.departments = treeRes.data.departments;
    this.projects = projList.filter((p) => !p.archived_at);
    // global 这一趟里混着两种东西：用户自己的个人文档 + 内置只读手册（scope 同为 global）。
    // 必须在这里就分开 —— 否则「个人文档」分组会连手册一起显示（用户 2026-10-07 报的）。
    this.builtinDocs = this.sortDocs(personalRes.data.filter((d) => d.is_builtin));
    this.personalDocs = this.sortDocs(personalRes.data.filter((d) => !d.is_builtin));

    const grouped: Record<string, WikiView[]> = {};
    for (const doc of deptWikiRes.data) {
      if (!doc.scope_id) continue;
      (grouped[doc.scope_id] ??= []).push(doc);
    }
    for (const key of Object.keys(grouped)) grouped[key] = this.sortDocs(grouped[key]);
    this.deptDocs = grouped;
  }

  /**
   * 目录(global + department)。**单独一趟**,失败只影响目录:
   * 拿不到就把这两个 scope 的目录当空,文档全部平铺在分组下,树本身照常显示。
   * 项目目录由 loadProjectDocs 各自维护,这里原样保留。
   */
  private async reloadFolders() {
    const keepProjects = (): Record<ScopeKey, WikiFolderView[]> => {
      const f: Record<ScopeKey, WikiFolderView[]> = {};
      for (const [k, v] of Object.entries(this.folders)) {
        if (k.startsWith('project:')) f[k] = v;
      }
      return f;
    };
    try {
      const [globalFoldersRes, deptFoldersRes] = await Promise.all([
        listWikiFolders('global'),
        listWikiFolders('department'),
      ]);
      const f = keepProjects();
      for (const folder of globalFoldersRes.data) {
        (f[makeKey('global', null)] ??= []).push(folder);
      }
      for (const folder of deptFoldersRes.data) {
        if (!folder.scope_id) continue;
        (f[makeKey('department', folder.scope_id)] ??= []).push(folder);
      }
      this.folders = f;
    } catch (e) {
      console.warn('[wikiTree] 文档目录加载失败,目录功能暂不可用(树本身不受影响)', e);
      this.folders = keepProjects();
    }
  }

  /**
   * 我直接所属的部门。同样**单独一趟且容错**:拿不到就当作「一个都没有」,
   * 部门节点不显示 ＋/📁(后端只允许在自己直接所属的部门下建目录/文档)。
   */
  private async reloadMyDepts() {
    try {
      const res = await listMineDepartments();
      this.myDeptIds = new Set(res.data.items.map((d) => d.id));
    } catch (e) {
      console.warn('[wikiTree] 我所属的部门加载失败,部门节点暂不显示新建入口', e);
    }
  }

  /**
   * 这个部门下我能不能新建目录/文档?只有**直接所属**的部门可以(子孙部门只读),
   * 超管例外(后端也放行)。服务端仍是最终裁决,这里只管按钮显不显示。
   */
  canWriteDept(deptId: string): boolean {
    return meStore.isAdmin || this.myDeptIds.has(deptId);
  }

  /** 项目树节点展开时懒加载该项目文档,同时加载项目目录 */
  async loadProjectDocs(projectId: string) {
    if (this.loadedProjects.has(projectId)) return;
    this.loadedProjects.add(projectId);
    try {
      const res = await listWikis('project', projectId);
      this.projectDocs = { ...this.projectDocs, [projectId]: this.sortDocs(res.data) };
    } catch (e) {
      this.loadedProjects.delete(projectId);
      console.error('[wikiTree] 加载项目文档失败', e);
      return;
    }
    // 目录单独一趟:拿不到就按空目录渲染,文档照样显示
    // (之前两者同在一个 Promise.all,目录 404 会让 projectDocs 永远 undefined →
    //  节点永远停在「加载中…」)
    const k = makeKey('project', projectId);
    try {
      const foldersRes = await listWikiFolders('project', projectId);
      this.folders = { ...this.folders, [k]: foldersRes.data };
    } catch (e) {
      console.warn('[wikiTree] 加载项目目录失败', e);
      this.folders = { ...this.folders, [k]: [] };
    }
  }

  /** 便捷方法:获取某个 scope:scope_id 下的目录列表 */
  getFolders(scope: string, scope_id: string | null): WikiFolderView[] {
    return this.folders[makeKey(scope, scope_id)] ?? [];
  }

  /**
   * 新建文档成功后**本地插一条**,让侧栏立刻出现(并且因为已经跳到它,天然是高亮态)。
   *
   * 为什么不用 `reloadDocs()`:那会先把 `folders` 清空再重新拉,侧栏会闪一下;
   * 而创建接口返回的本来就是完整的 `WikiDetailView`,插进去即可,不必再问服务端一遍。
   * 排序口径与 `sortDocs` 一致(按 last_modified_at 倒序),新文档时间最新所以排最前。
   *
   * ⚠️ 用 `upsert` 而不是裸插:**同一个 id 会替换而不是追加**。
   *    因为项目文档那条路径上,调用方会先 `loadProjectDocs()`(拉回来的列表里
   *    已经含这篇新文档)再 `addDoc()` —— 没有去重侧栏就会出现两条。
   */
  addDoc(doc: WikiView) {
    if (doc.scope === 'global') {
      // 内置文档走自己的桶（用户建不出内置文档，这里只是别让它落错桶）
      if (doc.is_builtin) this.builtinDocs = this.upsert(this.builtinDocs, doc);
      else this.personalDocs = this.upsert(this.personalDocs, doc);
      return;
    }
    if (!doc.scope_id) return;
    if (doc.scope === 'department') {
      const list = this.deptDocs[doc.scope_id] ?? [];
      this.deptDocs = { ...this.deptDocs, [doc.scope_id]: this.upsert(list, doc) };
      return;
    }
    // project:桶不存在就插不进去 —— 调用方(见 `WikiTreeActions.onCreateDoc`)会先
    // `loadProjectDocs()` 把桶建起来;万一那一步失败,这里静默跳过,
    // 下次展开这个项目时会从服务端拿到。
    const list = this.projectDocs[doc.scope_id];
    if (!list) return;
    this.projectDocs = { ...this.projectDocs, [doc.scope_id]: this.upsert(list, doc) };
  }

  /** 插到桶首、按 id **去重**(同 id 替换旧的),排序口径与 `sortDocs` 一致。 */
  private upsert(list: WikiView[], doc: WikiView) {
    return this.sortDocs([doc, ...list.filter((d) => d.id !== doc.id)]);
  }

  /**
   * 标题就地改(编辑器里打字时调):**只改本地缓存**,让侧栏那条立刻跟着变;
   * 落库由编辑器那边防抖负责,不在这里发请求(每个字符发一次会打爆接口)。
   */
  setDocTitle(docId: string, title: string) {
    this.patchDoc(docId, { title });
  }

  /**
   * 把某个文档的一份字段就地改掉(三个桶都扫一遍,它在哪个桶就改哪个)。
   *
   * ⚠️ 侧栏是**按 `folder_id` 现分组**的,所以改完 `folder_id` 那一条会自动挪到新目录下,
   *    不需要手工「从旧桶删、往新桶插」—— 那反而容易漏掉某个桶。
   */
  patchDoc(docId: string, patch: Partial<WikiView>) {
    const apply = (docs: WikiView[]) =>
      docs.map((d) => (d.id === docId ? { ...d, ...patch } : d));
    this.personalDocs = apply(this.personalDocs);
    this.builtinDocs = apply(this.builtinDocs);
    const dept: Record<string, WikiView[]> = {};
    for (const [k, v] of Object.entries(this.deptDocs)) dept[k] = apply(v);
    this.deptDocs = dept;
    const proj: Record<string, WikiView[]> = {};
    for (const [k, v] of Object.entries(this.projectDocs)) proj[k] = apply(v);
    this.projectDocs = proj;
  }

  /**
   * 把某个文档从侧栏摘掉(三个桶都扫一遍,它在哪个桶就从哪个桶删)。
   *
   * 与 `patchDoc` 同一套写法:`patchDoc` 是就地改字段,这个是就地删条目。
   * 为什么不用 `reloadDocs()`:那会先把 `folders` 清空再拉,侧栏闪一下。
   */
  removeDoc(docId: string) {
    const drop = (docs: WikiView[]) => docs.filter((d) => d.id !== docId);
    this.personalDocs = drop(this.personalDocs);
    this.builtinDocs = drop(this.builtinDocs);
    const dept: Record<string, WikiView[]> = {};
    for (const [k, v] of Object.entries(this.deptDocs)) dept[k] = drop(v);
    this.deptDocs = dept;
    const proj: Record<string, WikiView[]> = {};
    for (const [k, v] of Object.entries(this.projectDocs)) proj[k] = drop(v);
    this.projectDocs = proj;
  }

  /**
   * 移动文档到目录(`folderId = null` 表示移出目录)。
   * 只发一次 PATCH,回来后就地改 `folder_id` —— **不整树刷新**,侧栏不闪。
   * 目标目录合不合法(存在、且 scope/scope_id 与文档一致)由后端裁决。
   */
  async moveDoc(docId: string, folderId: string | null) {
    const res = await updateWiki(docId, { folder_id: folderId });
    this.patchDoc(docId, { folder_id: res.data.folder_id ?? null });
    return res.data;
  }

  /**
   * 删除文档(后端是软删除 + 写审计日志)。删完**就地摘掉**侧栏那一条。
   *
   * ⚠️ 权限:后端 `service::delete` 用的判据是 `WikiPerm::Write` —— 和**编辑同一个权限**,
   *    所以前端直接复用 `writable(doc)`(`can_write !== false`)当开关就够了,不用加字段。
   * ⚠️ 调用方还要负责「删掉的正好是编辑器里打开的那篇」时的跳转,见 `WikiTreeActions.onDeleteDoc`。
   */
  async deleteDoc(docId: string) {
    await deleteWiki(docId);
    this.removeDoc(docId);
  }

  // —— 目录写操作:改完统一整树刷新,顺带把已展开的项目重新拉一遍 ——
  async createFolder(input: CreateWikiFolderInput) {
    const res = await createWikiFolder(input);
    await this.reloadDocs();
    return res.data;
  }

  async renameFolder(folderId: string, name: string) {
    const res = await renameWikiFolder(folderId, name);
    await this.reloadDocs();
    return res.data;
  }

  async deleteFolder(folderId: string) {
    await deleteWikiFolder(folderId);
    await this.reloadDocs();
  }

  private sortDocs(docs: WikiView[]) {
    return [...docs].sort((a, b) => b.last_modified_at.localeCompare(a.last_modified_at));
  }
}

export const wikiTree = new WikiTreeStore();
