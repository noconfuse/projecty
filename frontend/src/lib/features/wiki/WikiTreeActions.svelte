<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createWiki, type WikiFolderView, type WikiScope, type WikiView } from '$lib/api/wikis';
  import { wikiTree } from './wiki-tree.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import CreateFolderDialog from './CreateFolderDialog.svelte';
  import FolderGrantsDialog from './FolderGrantsDialog.svelte';

  /**
   * 知识库侧栏树(`WikiTreeNav`)上那些 ＋/📁/✎/🗑 按钮的**执行端**。
   *
   * 侧栏只负责 `dispatchEvent`,本组件负责发请求 / 弹输入框 —— 侧栏保持纯展示,
   * 而且同一套行为在 `/wiki`(列表页)和 `/wiki/[wikiId]`(编辑器页)都生效,
   * 不必往两个页面里各塞一份。
   *
   * ⚠️ 挂在 `AppShell` 顶层(与 `SearchPalette` 同层),**不**放进侧栏内部:
   *    侧栏是 `overflow-y: auto` 的滚动容器,弹窗不该跟着滚。
   *    ⚠️ 2026-10-01 之前这四个事件全仓零监听 —— 点了没反应,目录功能等于没接上。
   *
   * 六个事件:
   *  - `wiki:create-doc`    { scope, scope_id, folder_id } → **直接建好,不弹窗**(见下)
   *  - `wiki:create-folder` { scope, scope_id }            → CreateFolderDialog(目录名 + 授权)
   *  - `wiki:rename-folder` WikiFolderView                 → promptDialog 预填原名
   *  - `wiki:delete-folder` WikiFolderView                 → confirmDialog 后删(只删目录,文档留在分组下)
   *  - `wiki:folder-perms`  WikiFolderView                 → FolderGrantsDialog(2026-10-08 新增)
   *  - `wiki:delete-doc`    WikiView                       → confirmDialog 后删(2026-10-02 新增)
   *
   * ⚠️ 新建文档**不走弹窗**(2026-10-01 用户明确要求「不要弹窗,直接在目录下展示未命名文档
   *    选中状态,右侧改标题」):点 ＋ 就用占位标题建好、本地插进侧栏、跳到编辑器 ——
   *    侧栏那一条会带 `active` 高亮;真正的名字在编辑器顶部那个大标题框里改,
   *    改的时候侧栏跟着变(见 `wiki-tree.svelte.ts` 的 `setDocTitle` 与编辑器页的 `onTitleInput`)。
   *
   *    连带影响(都不是 bug,是这条流程的代价):
   *    - 个人文档的**可见范围**不再在创建时选,默认 private;要改去编辑器页的「权限」抽屉。
   *    - **目录归属**由点的是哪个 ＋ 决定:分组上的 ＋ → 不归任何目录(平铺在分组下),目录里的 ＋ → 那个目录。
   *    - 建完**不调 `reloadDocs()`** —— 创建响应里就是完整的 `WikiDetailView`,本地插一条即可,
   *      而 `reloadDocs()` 会先把 `folders` 清空再拉,侧栏会闪一下(它现在是列表页删除/新建在调)。
   */

  /** 新建文档的占位标题。⚠️ 编辑器页标题框的 placeholder 也用这个词 ——
   *  同一个状态只能有一个名字(以前这里是「未命名文档」、placeholder 是「无标题文档」)。 */
  const UNTITLED = '未命名文档';

  type CreateDocDetail = { scope: WikiScope; scope_id: string | null; folder_id: string | null };

  /** 防连点:创建要走一趟网络,连点两下会建出两篇 */
  let creating = false;

  // 新建目录弹窗 / 目录权限弹窗的状态。两个弹窗都是自包含组件(见各自文件头)。
  let createOpen = $state(false);
  let createScope = $state<WikiScope>('global');
  let createScopeId = $state<string | null>(null);
  let permOpen = $state(false);
  let permFolder = $state<WikiFolderView | null>(null);

  async function onCreateDoc(event: Event) {
    if (creating) return;
    const detail = (event as CustomEvent<Partial<CreateDocDetail>>).detail ?? {};
    const scope = (detail.scope ?? 'global') as WikiScope;
    creating = true;
    try {
      const res = await createWiki({
        scope,
        scope_id: detail.scope_id ?? undefined,
        title: UNTITLED,
        folder_id: detail.folder_id ?? null,
        // 不传 source:正文留空(Notion 式),标题只存在于标题框。
        // 以前这里塞 `# ${UNTITLED}\n\n开始编辑...`,于是正文第一行又写了一遍标题;
        // 而**改标题不会同步正文** —— 实测「团队周报 v2」的正文里还停在「团队周报」,
        // 「测试文档」的正文里还停在「新标题」。导出的 .md 由后端 export_markdown
        // 补标题行,所以导出文件照样有标题。
      });
      // 项目文档是**懒加载**的:桶还没建就插不进去(典型场景是在**收起的**项目行上
      // 直接点 ＋)。`loadProjectDocs` 对「已加载」会立刻返回,所以无脑调一次是安全的;
      // 它拉回来的列表里已经含这篇新文档,`addDoc` 再插一次由它自己按 id 去重。
      if (res.data.scope === 'project' && res.data.scope_id) {
        await wikiTree.loadProjectDocs(res.data.scope_id);
      }
      // 本地插一条 → 侧栏立刻出现、并且因为已经跳到它所以是高亮态。
      // (不 await 整树刷新:那会先清空 folders,侧栏闪一下)
      wikiTree.addDoc(res.data);
      goto(`/wiki/${res.data.id}`);
    } catch (e) {
      toastErr(e, '创建失败');
    } finally {
      creating = false;
    }
  }

  // —— 目录:新建 / 重命名 / 删除 ——

  /**
   * 新建目录。2026-10-08 起从 `promptDialog`(只问名字)换成 `CreateFolderDialog`
   * (目录名 **+ 授权**) —— 用户要的就是「建目录时顺手把给谁用定了」。
   *
   * 真正的创建与授权都在那个弹窗里:授权接口要**目录 id**,所以只能先建目录、再逐条授权。
   */
  function onCreateFolder(event: Event) {
    const detail = (event as CustomEvent<{ scope: WikiScope; scope_id: string | null }>).detail;
    createScope = detail.scope;
    createScopeId = detail.scope_id ?? null;
    createOpen = true;
  }

  /** 目录权限:管理一个**已有目录**的授权。入口在侧栏目录行的 🔑,只对能管的目录显示。 */
  function onFolderPerms(event: Event) {
    permFolder = (event as CustomEvent<WikiFolderView>).detail;
    permOpen = true;
  }

  async function onRenameFolder(event: Event) {
    const folder = (event as CustomEvent<WikiFolderView>).detail;
    const name = await promptDialog({
      title: '重命名目录',
      label: '目录名',
      initial: folder.name,
      confirmLabel: '保存',
    });
    const trimmed = name?.trim();
    if (!trimmed || trimmed === folder.name) return;
    try {
      await wikiTree.renameFolder(folder.id, trimmed);
      toast.success('目录已重命名');
    } catch (e) {
      toastErr(e, '重命名失败');
    }
  }

  async function onDeleteFolder(event: Event) {
    const folder = (event as CustomEvent<WikiFolderView>).detail;
    const ok = await confirmDialog({
      title: '删除目录',
      message: `确定删除目录「${folder.name}」吗？目录里的文档不会被删除，只是不再属于任何目录。`,
      confirmLabel: '删除',
      danger: true,
    });
    if (!ok) return;
    try {
      await wikiTree.deleteFolder(folder.id);
      toast.success('目录已删除');
    } catch (e) {
      toastErr(e, '删除目录失败');
    }
  }

  /**
   * 删掉的正好是**编辑器里当前打开的那篇**时，必须离开 —— 否则编辑器会停在一篇
   * 已经删掉的文档上（标题、正文、协作连接全都指向一个 404）。
   *
   * 一律回知识库首页 `/wiki`，不按 scope 分流（2026-11-23 用户反馈）：
   * 删除是从**知识库侧栏**发起的，用户心智还在知识库；把项目文档送去
   * `/projects/<key>/wiki`（工作台的项目文档 tab）等于换了模块，很突兀。
   * ⚠️ 这与编辑器页的「返回」按钮 `goBack()` 不是一回事 —— 那是「回到我来处」，
   *    按来源回项目页合理；删除是破坏性动作，回来源反而可能又落回这篇已删文档
   *    （所以也不用 `history.back()`）。两种语义，别再共用同一套跳转口径。
   */
  function leaveIfOpen(doc: WikiView) {
    if (page.params.wikiId !== doc.id) return;
    goto('/wiki');
  }

  /**
   * 删除文档。⚠️ 这是**破坏性操作**，一律先弹确认框（文案与项目文档列表页那份逐字一致）。
   *
   * 权限由后端裁决（`service::delete` 用 `WikiPerm::Write`，和编辑同一个权限），
   * 侧栏那边用 `writable(doc)` 决定 🗑 显不显示 —— 两道判断，不互相替代。
   */
  async function onDeleteDoc(event: Event) {
    const doc = (event as CustomEvent<WikiView>).detail;
    const ok = await confirmDialog({
      title: '删除文档',
      message: `确定删除「${doc.title}」吗？此操作不可撤销。`,
      confirmLabel: '删除',
      danger: true,
    });
    if (!ok) return;
    try {
      await wikiTree.deleteDoc(doc.id);
      toast.success('文档已删除');
      leaveIfOpen(doc);
    } catch (e) {
      toastErr(e, '删除文档失败');
    }
  }

  onMount(() => {
    window.addEventListener('wiki:create-doc', onCreateDoc);
    window.addEventListener('wiki:create-folder', onCreateFolder);
    window.addEventListener('wiki:rename-folder', onRenameFolder);
    window.addEventListener('wiki:delete-folder', onDeleteFolder);
    window.addEventListener('wiki:folder-perms', onFolderPerms);
    window.addEventListener('wiki:delete-doc', onDeleteDoc);
  });
  onDestroy(() => {
    window.removeEventListener('wiki:create-doc', onCreateDoc);
    window.removeEventListener('wiki:create-folder', onCreateFolder);
    window.removeEventListener('wiki:rename-folder', onRenameFolder);
    window.removeEventListener('wiki:delete-folder', onDeleteFolder);
    window.removeEventListener('wiki:folder-perms', onFolderPerms);
    window.removeEventListener('wiki:delete-doc', onDeleteDoc);
  });
</script>

<!-- 两个弹窗挂在组件自己的模板里(组件挂在 AppShell 顶层,弹窗不跟着侧栏滚) -->
<CreateFolderDialog
  open={createOpen}
  scope={createScope}
  scope_id={createScopeId}
  onClose={() => (createOpen = false)}
/>

<FolderGrantsDialog open={permOpen} folder={permFolder} onClose={() => (permOpen = false)} />
