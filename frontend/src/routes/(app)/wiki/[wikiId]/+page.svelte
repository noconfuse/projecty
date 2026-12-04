<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { getWiki, updateWiki, updateWikiContent, createBookmark, listVersions, restoreVersion, uploadWikiImage, uploadWikiFile, listGrants, addGrant, revokeGrant, exportWiki, listWikis, listBacklinks, type WikiDetailView, type BacklinkView, type WikiVersionView, type WikiGrantView, type WikiVisibility, type WikiView } from '$lib/api/wikis';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import { onMount, onDestroy, untrack } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import * as Y from 'yjs';
  import { YjsCollabProvider } from '$lib/api/collab';
  import WikiEditor from '$lib/components/WikiEditor.svelte';
  import WikiAttachmentPreview from '$lib/components/WikiAttachmentPreview.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { session } from '$lib/features/auth/session.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { listWikiTaskLinks, addTaskWikiLink, removeTaskWikiLink, type WikiTaskLinkView } from '$lib/api/wiki-links';
  import type { MentionPopupState } from '$lib/features/wiki/mention-popup';
  import { listAllProjects, listProjectMembers } from '$lib/api/projects';
  import { listAllProjectTasks } from '$lib/api/tasks';
  import TaskCreateModal from '$lib/features/task-create/TaskCreateModal.svelte';
  import { getOrgTree } from '$lib/api/departments';
  import { listMentionableUsers } from '$lib/api/users';
  import type { OrgTreeMember, TaskView } from '$lib/api/types';
  import { wikiTree } from '$lib/features/wiki/wiki-tree.svelte';
  import GrantEditor from '$lib/features/wiki/GrantEditor.svelte';
  import DocTemplatePicker from '$lib/features/wiki/DocTemplatePicker.svelte';
  import DocTemplateManager from '$lib/features/wiki/DocTemplateManager.svelte';
  import { createDocTemplate, type DocTemplateView } from '$lib/api/doc-templates';
  import type { GrantInput, GrantRow } from '$lib/features/wiki/grants';
  import { formatDate, formatDateTime, formatRelativeTime } from '$lib/format';
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { changesAgainstPrevious, changeAgainst, changeSummary, currentVersion, type VersionChange } from '$lib/features/wiki/version-changes';
  import { collapseContext, hasChanges, lineCount } from '$lib/features/wiki/text-diff';
  import { isBodyEmpty } from '$lib/features/wiki/body-empty';
  import {
    decodeLineAuthors,
    lineAuthorsForDiff,
    attachAuthors,
    hasAnyAuthor,
    authorName,
    authorTime,
    type LineAuthor,
  } from '$lib/features/wiki/version-change-authors';

  const wikiId = $derived(decodeURIComponent(page.params.wikiId ?? ''));
  const projectKey = $derived(page.url.searchParams.get('project') ?? '');
  /** agentd 在 agent 局部编辑后自动打开本文档时带的定位串（`?agentFocus=`）：滚过去并短暂高亮。 */
  const agentFocus = $derived((page.url.searchParams.get('agentFocus') ?? '').trim());
  /**
   * 沉浸式（助手端 iframe）：`?embed=1` 时 `(app)/+layout` 已跳过 AppShell 外壳，这里再
   * 拦住所有会把 iframe 导航走的站内跳转 —— 窄栏里跳出去就回不来了。编辑/协同/保存不动。
   */
  const embed = $derived(page.url.searchParams.get('embed') === '1');

  let wiki = $state<WikiDetailView | null>(null);
  let versions = $state<WikiVersionView[]>([]);
  /** 当前 `versions` 是否带正文（markdown）—— 默认不带（轻量），点「查看变更」按需加载。 */
  let versionsWithContent = $state(false);
  let loading = $state(true);
  /**
   * 加载失败的原因。`403` / `404` 各对应一个**整页空占位**（见模板末尾的 `{:else if loadFallback}`）——
   * 只弹一个底部 toast、正文区一片空白，用户既不知道发生了什么，也不知道下一步能去哪。
   * 其它错误（网络 / 500）也走占位，但额外给一个「重试」。
   */
  let loadError = $state<{ status: number; message: string } | null>(null);
  // 抽屉过渡尊重系统「减少动态效果」：开启时 duration 归 0，元素照常显隐只是不滑动。
  let reducedMotion = $state(typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  const drawerFade = $derived(reducedMotion ? { duration: 0 } : { duration: 140 });
  const drawerFly = $derived(reducedMotion ? { duration: 0, x: 40 } : { duration: 200, x: 40 });
  let showHistory = $state(false);
  // 文档模板（docs/20 §7）：选择面板 / 管理面板各一个独立弹窗；「另存为模板」在顶栏那个下拉里（saveAsTemplate）
  let showTemplates = $state(false);
  let showTemplateManager = $state(false);
  // 正文里被点开的附件链接（null = 未打开）。编辑器只负责上报，弹窗由本页持有。
  let previewTarget = $state<{ url: string; name: string } | null>(null);
  let newBookmarkMsg = $state('');
  // 变更对比弹窗：null = 关闭。`diffAgainstCurrent` = 基准换成编辑器里的当前正文。
  let diffTarget = $state<WikiVersionView | null>(null);
  let diffAgainstCurrent = $state(false);

  // WS 协作状态（Y.Doc 是 class 实例，$state 不会深度 proxy，安全）
  let ydoc = $state<Y.Doc | null>(null);
  let provider = $state<YjsCollabProvider | null>(null);
  let wsStatus = $state<'offline' | 'connecting' | 'connected' | 'synced' | 'disconnected' | 'error'>('offline');
  let wsError = $state('');
  let writeEnabled = $state(true);
  let lastSyncText = $state('');

  // 首次播种: WS synced(服务端内容为准) 或 WS 失败(REST 降级, 用 markdown 原文种子) 后,
  // 且编辑器 collab 就绪(onReady) 时执行一次
  let syncedOnce = false;
  let wsFailed = false;
  let seeded = false;

  function maybeSeed() {
    if (seeded || !editorRef) return;
    if (!syncedOnce && !wsFailed) return;
    seeded = true;
    // 正文留空:没同步到内容时也不要拿标题当种子(理由见 WikiTreeActions.onCreateDoc)
    const seed = lastSyncText;
    lastSyncText = editorRef.syncAndSeed(seed);
    // ⚠️ 这句 `dirty = false` 现在**仍然是空操作**，但理由和原来记的不一样了：
    //    播种走的是 `collabService.applyTemplate`（Yjs 驱动）⇒ `markdownUpdated` 不触发
    //    （「Yjs 变更不回调」那件事，见技能 projecty-wiki-editor-integration §5.17）；
    //    而 2026-10-10 补的那条**安全网**（盯 XmlFragment）虽然会在 250ms 后回调一次
    //    `onEditorContent`，但上面那行 `lastSyncText = syncAndSeed(seed)` 已经把它要报的值填进去了
    //    ⇒ 被 `onEditorContent` 第一行的 `===` 挡掉，依旧不会置 dirty。
    //    留着这句是为了将来若有人改掉上面那行的赋值，它会立刻变成必要的那道保险。
    dirty = false;
    if (saveTimer) { clearTimeout(saveTimer); saveTimer = null; }
    revealAgentFocus();
  }

  /** 把 agent 刚改的那段滚到眼前并高亮。
   *  正文可能还在协作同步（自动打开时 agent 的 update 未必已到），短轮询最多约 8 秒。 */
  function revealAgentFocus() {
    const text = agentFocus;
    if (!text) return;
    let tries = 0;
    const tick = () => {
      if (editorRef?.revealText(text)) return;
      if (++tries < 20) setTimeout(tick, 400);
    };
    setTimeout(tick, 120);
  }

  // 纯 REST fallback 自动保存（WS 未连时启用）
  let dirty = $state(false);
  let saveState = $state<'idle' | 'saving' | 'saved'>('idle');
  let saveTimer: ReturnType<typeof setTimeout> | null = null;

  // 反向链接（docs/15 §8）：哪些**别的**文档引用了这篇。
  // ⚠️ 只在打开文档时拉一次 —— 反链取决于别的文档，在本页编辑不会改变它。
  let backlinks = $state<BacklinkView[]>([]);

  async function loadBacklinks(id: string) {
    try {
      backlinks = (await listBacklinks(id)).data;
    } catch {
      // 反链是锦上添花：拿不到就整块不渲染，不弹报错打扰用户
      backlinks = [];
    }
  }

  // 文档级授权。**表单状态在 `GrantEditor` 里**，这里只留「列表 + 提交中」。
  let showGrants = $state(false);
  let grants = $state<WikiGrantView[]>([]);
  let grantSubmitting = $state(false);

  // ⚠️ 内置只读手册（产品使用手册）**不给**这个入口：它随二进制发布、对任何人不可写，
  //    授权对它没有意义（授出去的 write 是空头支票）。后端 `require_grant_manager` 也拒
  //    内置文档（返回 403）—— 这里是**入口层**判据（按钮先消失，不让用户白点一下再吃报错）。
  //
  // ⚠️ 超管也要算：后端 `require_grant_manager` 的判据是「创建者 **或** 超管」，
  //    前端只认创建者会让超管在别人的文档上明明有权却看不到入口（前后端不一致）。
  //
  // 2026-10-16 起项目文档也开这个入口：**只为拨可见范围**（项目验收报告要发给没账号的
  // 甲方这类场景）。抽屉里的「额外授权」段对项目文档换成提示 —— 后端 `require_grant_manager`
  // 仍拒 project scope，文档级授权走项目成员管理，不在这里开口子。
  const canManageGrants = $derived(
    (wiki?.created_by === meStore.current?.id || meStore.isAdmin) &&
      !wiki?.is_builtin
  );

  /**
   * 「从模板开始」提示的显示条件：正文还是空的、我能写、且不是内置只读内容。
   *
   * ⚠️ 判据用 `lastSyncText`（编辑器已确认落地的正文），**不要**换成 `wiki.markdown` ——
   *    后者是打开文档那一刻的快照，用户把正文全删了它也不会变，提示就再也回不来。
   * ⚠️⚠️ 判空必须走 `isBodyEmpty()`，**不能写 `.trim()`** —— 库里对空文档存的是 `'<br />\n\n'`
   *    （2026-10-10 实测），`.trim()` 之后还剩 `<br />` ⇒ 判据恒为「非空」⇒ 提示永远不出现。
   * ⚠️ 这就是「新建文档时选模板」的落点：侧栏 ＋ 是**故意不弹窗**的（点下去直接建一篇空文档，
   *    2026-10-01 用户要求），所以真正的选模板时刻是「正盯着一篇空文档」的这一秒。
   */
  const showTemplateHint = $derived(
    !!wiki && writeEnabled && !wiki.is_builtin && !loading && isBodyEmpty(lastSyncText),
  );

  /**
   * 套用模板 = 用模板正文**整段替换**当前正文。
   *
   * ⚠️⚠️ **必须手动调一次 `onEditorContent`**，不能指望编辑器自己回调。原因（2026-10-09 实测查明）：
   *    套用走的是 `collabService.applyTemplate` ⇒ 改的是 **Y.Doc**，再由 y-prosemirror 把变化
   *    应用进 ProseMirror；而 y-prosemirror 造这些事务时**写死了 `addToHistory: false`**
   *    （`y-prosemirror/src/plugins/sync-plugin.js` 的 `get _tr`），Milkdown 的 listener
   *    （`@milkdown/plugin-listener` 的 `apply`）见这个 meta 就 `return` ⇒
   *    **`markdownUpdated` 对任何 Yjs 驱动的变更都不触发**（远端协作者的编辑同样不触发）。
   *    后果两条，都不报错：① `lastSyncText` 不动 ⇒「正文还是空的」提示一直挂着；
   *    ② 离线（WS 断了）时 `dirty` 永远不置位 ⇒ 正文不会被那条 2s 防抖的 REST 保存兜住。
   *    ⇒ 所以这里复用 `onEditorContent` 这个**唯一出口**（它会自己判在线/离线），别内联重写一遍。
   *
   * ⚠️ 2026-10-10 补了安全网之后（见 `onEditorContent` 后面那个 `$effect`），**不手动喂这一口也能到**
   *    —— 那条安全网 250ms 后会用同样的值调一次 `onEditorContent`。但仍然**保留**这一口，因为它：
   *    ① 让 `lastSyncText` **立刻**对齐（没有 250ms 窗口，提示/脏标记不会慢半拍）；
   *    ② 覆盖 `getMarkdown()` 万一还没跟上（`?? tpl.source` 那个兜底）；
   *    ③ 重复调用零副作用（`onEditorContent` 第一行就 `===` 挡掉）。
   */
  async function applyDocTemplate(tpl: DocTemplateView) {
    if (!wiki || !writeEnabled) return;
    // 「整段替换」的确认从 DocTemplatePicker 搬到了这里（2026-10-09）：确认文案要说模板名，
    // 而选择弹窗只知道自己在选哪一个、不知道当前文档有多满。
    // ⚠️ 判空同样走 `isBodyEmpty()`：空文档的 markdown 是 `'<br />\n\n'`，
    //    用 `.trim()` 会在**空文档**上多弹一次「会用…替换当前正文」的确认。
    if (!isBodyEmpty(editorRef?.getMarkdown())) {
      const ok = await confirmDialog({
        title: '套用模板',
        message: `会用「${tpl.title}」的正文替换当前正文，当前内容会被覆盖。`,
        confirmLabel: '替换',
        danger: true,
      });
      if (!ok) return;
    }
    editorRef?.replaceContent(tpl.source);
    onEditorContent(editorRef?.getMarkdown() ?? tpl.source);
    showTemplates = false;
    toast.success('已套用模板');
  }

  /**
   * 把当前文档的正文存成一个新模板（顶栏下拉的菜单项，2026-10-09 从 `DocTemplatePicker` 搬来）。
   *
   * ⚠️ 正文取**当下**的编辑器内容，不是打开时的快照 —— 用户可能先改了两个字再来存。
   * ⚠️ 模板是**全局共享**的：存下去全公司都能用（表里没有 project_id / department_id）。
   */
  async function saveAsTemplate() {
    if (!wiki || !writeEnabled) return;
    const source = editorRef?.getMarkdown() ?? '';
    // ⚠️ 同样别用 `.trim()`：空文档的 markdown 是 `'<br />\n\n'`，用 trim 会**存出一篇空模板**。
    if (isBodyEmpty(source)) {
      toast.info('当前文档还没有正文，没什么可存的');
      return;
    }
    const name = await promptDialog({
      title: '另存为模板',
      message: '把当前文档的正文存成模板，之后新建文档可以直接套用。模板是全公司共享的。',
      label: '模板名',
      initial: wiki.title.trim() || '新模板',
      placeholder: '如：项目立项评审',
      confirmLabel: '保存',
    });
    const title = name?.trim();
    if (!title) return;
    try {
      await createDocTemplate({ title, source });
      toast.success('模板已保存');
    } catch (e) {
      // 同名时后端回 409「同名模板已存在」，`toastErr` 会把它显示出来
      toastErr(e, '保存模板失败');
    }
  }

  const WS_BASE = (import.meta.env.VITE_WS_BASE as string) ||
    (location.protocol === 'https:' ? `wss://${location.host}` : `ws://${location.host}`);

  /**
   * 协作代际：`teardownCollab` / `startCollab` 各 +1。
   *
   * ★ 旧 provider 的事件**会迟到**：`YjsCollabProvider.disconnect()` 同步发一次
   *   `status:'disconnected'`（collab.ts:235），`ws.onclose` 还会**再异步发一次**（collab.ts:224）。
   *   迟到的那个落在**下一篇**文档的 `loading = true` 之后，会把新文档的 loading 提前打成 false
   *   → 编辑器比新文档的 ydoc 先挂载 → 协同绑不上 → 正文空 + 敲字静默丢失。
   *   （2026-10-02 实测：切换后 t=16ms loading 变 false，t=24ms 才 new Y.Doc()）
   *   顺带它还设了 `wsFailed = true`，把 maybeSeed 的 `seeded` 闩用假信号消费掉。
   *   所以每个 provider 事件处理器都要先核对代际。
   */
  let collabGen = 0;

  function teardownCollab() {
    collabGen++; // 立刻让旧 provider 的迟到事件全部失效
    provider?.disconnect();
    provider = null;
    ydoc?.destroy();
    ydoc = null;
  }

  let loadSeq = 0;
  async function loadDoc(id: string) {
    // 树内切换文档时路由组件被复用,必须重置全部文档级状态,否则残留状态会串到新文档
    const seq = ++loadSeq;
    teardownCollab();
    // 切文档前把还没落库的标题补一次 —— 此时 wiki 还是上一篇,saveTitle 内部会先取走 id
    if (titleTimer) void saveTitle();
    wiki = null;
    versions = [];
    dirty = false;
    saveState = 'idle';
    if (saveTimer) { clearTimeout(saveTimer); saveTimer = null; }
    showHistory = false;
    showGrants = false;
    taskLinks = [];
    backlinks = [];
    diffTarget = null;
    diffAgainstCurrent = false;
    syncedOnce = false;
    wsFailed = false;
    seeded = false;
    lastSyncText = '';
    wsStatus = 'offline';
    wsError = '';
    writeEnabled = true;
    // @ 引用浮层（docs/20）：数据源范围跟随文档所属范围（项目文档收窄到本项目的成员/文档/任务），
    // 切文档必须让候选区**重新加载**——否则上篇的项目成员会残留在个人文档里。
    mentionSourceReady = false;
    mentionSource = [];
    mentionState = null;
    mentionDismissedFrom = null;
    loading = true;
    loadError = null;
    try {
      const res = await getWiki(id);
      if (seq !== loadSeq) return; // 期间已切到其他文档,丢弃过期结果
      wiki = res.data;
      lastSyncText = wiki.markdown || '';
      void loadBacklinks(id);
      void loadTaskLinks(id);
      const v = await listVersions(id);
      versions = v.data.items;
      versionsWithContent = false;
      startCollab();
    } catch (e) {
      if (seq !== loadSeq) return;
      const status = e instanceof ApiClientError ? e.status : 0;
      loadError = { status, message: e instanceof Error ? e.message : '加载文档失败' };
      // ⚠️ 403 / 404 不再弹 toast —— 整页占位已经把它说清楚了，再来一条底部提示是纯噪音。
      if (status !== 403 && status !== 404) toastErr(e, '加载文档失败');
      loading = false;
    }
  }

  // wikiId 变化即重载:onMount 只跑一次,无法响应侧栏 /wiki/a → /wiki/b 的复用导航。
  // loadDoc/teardown 读写 ydoc 等响应式状态,必须 untrack,否则异步完成写入会触发本 effect 无限重跑
  $effect(() => {
    const id = wikiId;
    if (!id) return;
    untrack(() => void loadDoc(id));
    return () => untrack(teardownCollab);
  });

  function startCollab() {
    const gen = ++collabGen;
    ydoc = new Y.Doc();
    const token = session.accessToken;
    if (!token) { wsStatus = 'error'; wsError = '未登录'; loading = false; return; }
    provider = new YjsCollabProvider(wikiId, ydoc, token, WS_BASE);

    provider.on('status', ({ status, message }) => {
      if (gen !== collabGen) return; // 旧 provider 的迟到事件
      wsStatus = status;
      if (status === 'error' && message) wsError = message;
      // WS 连不上也放行渲染, 走 REST 降级保存 (provider 无自动重连, 一次失败即降级播种)
      if (status === 'error' || status === 'disconnected') {
        if (!syncedOnce) { wsFailed = true; maybeSeed(); }
        if (loading) loading = false;
      }
    });

    provider.on('message', ({ type, message }) => {
      if (gen !== collabGen) return; // 旧 provider 的迟到事件
      if (type === 'error') {
        wsError = message;
        wsStatus = 'error';
        toast.error('协作错误: ' + message);
      }
    });

    provider.on('synced', ({ synced }) => {
      if (gen !== collabGen) return; // 旧 provider 的迟到事件
      if (synced && ydoc) {
        // 服务端内容已进入 Y.Doc; 编辑器就绪后由 maybeSeed 完成迁移/对齐
        syncedOnce = true;
        maybeSeed();
        dirty = false;
        loading = false;
      }
    });

    provider.on('perm_changed', ({ write, initial }) => {
      if (gen !== collabGen) return; // 旧 provider 的迟到事件
      // ⚠️⚠️ 必须跟**上一帧**比，不能只看新值。后端 `recheck_wiki_peers`（可见范围 /
      //    授权变更后触发）是**无条件**给每个在线协作者推一帧的 —— 权限一个字没变也推。
      //    只按 `write` 分支的话，「我本来就一直可写」也会弹一条假的「恢复编辑权限」，
      //    和真正的「已恢复默认可见范围 / 已授权」叠成**两条 toast**（2026-10-09 实测）。
      //    同理，只读用户会被别人每一次改授权刷出一条假的「权限已变更，当前为只读态」。
      const changed = write !== writeEnabled;
      writeEnabled = write;
      if (initial) return; // 握手初始帧静默处理,只设置只读态
      if (!changed) return; // 权限没真变 ⇒ 不提示(后端重算不算变更)
      if (!write) toast.info('权限已变更,当前为只读态');
      else toast.success('恢复编辑权限');
    });

    provider.on('evicted', () => {
      if (gen !== collabGen) return; // 旧 provider 的迟到事件
      writeEnabled = false;
      toast.error('您已被移出项目,协作连接已断开');
    });

    provider.connect();
  }

  // 编辑器 markdown 变化 (本地编辑 + 远端协同到达都会触发): 刷新脏标记, WS 断开时 REST 降级保存
  function onEditorContent(markdown: string) {
    if (markdown === lastSyncText) return;
    lastSyncText = markdown;
    if (wsStatus === 'synced' || wsStatus === 'connected') return; // 协作在线时 CRDT 自动落库, 不算脏
    dirty = true;
    saveState = 'idle';
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(forceSave, 2000);
  }

  /**
   * 正文变化的**安全网**：直接盯 Y.Doc 里的**真源**（`prosemirror` 那个 XmlFragment）。
   *
   * ⚠️⚠️ 为什么光靠编辑器回调不够（2026-10-10 实测定位到的 bug）：`WikiEditor` 里唯一的通知源是
   *    Milkdown 的 `markdownUpdated`，而 `@milkdown/plugin-listener` 的 `state.apply` 里写着
   *    `if (!(tr.docChanged || tr.storedMarksSet) || tr.getMeta('addToHistory') === false) return;`
   *    —— **Yjs 驱动的变更全都带这个 meta**（y-prosemirror 写死的）⇒ 它们**不进 listener 自己的
   *    `prevDoc` 基线**。于是「正文是靠 Yjs 同步进来的」那篇文档，基线一直停在**打开时的空文档**；
   *    用户把正文删空 ⇒ 新 doc 与陈旧基线 `.eq()` 相等 ⇒ `markdownUpdated` **一次都不触发**。
   *    用户报的现象（2026-10-09）：「文档有了内容然后删空内容后（提示）再也没有出现了」。
   *    ⚠️ 这也解释了为什么「一路本地敲出来」的文档是好的 —— 本地编辑不带那个 meta，基线被带对了。
   *
   * ⚠️⚠️ **别改成盯 `content` 那个 Y.Text**（我第一版就是这么写的，实测**修不好**）：那个 Y.Text 只是
   *    一份**镜像**，由 `WikiEditor` 的 `markdownUpdated` 回调（`applyTextDiff`）维护 ——
   *    而本 bug 恰恰是那个回调不触发 ⇒ 镜像也一起不动，盯它等于盯一个同样不响的东西。
   *    真正会被写的是 `prosemirror` 这个 XmlFragment（y-prosemirror 把 PM 的变更直接落到它上面），
   *    所以只有它能反映「正文现在长什么样」。
   *
   * ⚠️ 为什么盯 Y.Doc 而不是给编辑器再加一个 ProseMirror 插件：`WikiEditor` 文件头有硬警告 ——
   *    往 ProseMirror / Crepe 管的 DOM 或 Y 类型上**写**会打出无限乒乓（实测把渲染进程打挂）。
   *    这里**只读**（`observeDeep` 不改任何东西），并且复用 `onEditorContent` 这个**唯一出口**
   *    （它自己判在线/离线、自己防重复），不在页面里另起一套落库逻辑。
   *
   * ⚠️ 250ms 是**故意的**：比 listener 的 200ms 防抖宽一档 ⇒ 正常编辑仍由 listener 先报，
   *    这里只在 listener 漏报时兜底。`onEditorContent` 第一行就是「值没变直接 return」，
   *    所以两条来源重叠时不会产生多余的状态写入。
   * ⚠️ `ydoc` 是本 effect 唯一读的响应式状态 ⇒ 切文档（新 Y.Doc）时自动重建观察者；
   *    `editorRef` 只在定时器里读（不进依赖），避免编辑器挂载时白重建一次。
   */
  $effect(() => {
    const doc = ydoc;
    if (!doc) return;
    const truth = doc.getXmlFragment('prosemirror');
    let timer: ReturnType<typeof setTimeout> | null = null;
    const onDocChange = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        timer = null;
        if (!editorRef) return;
        onEditorContent(editorRef.getMarkdown());
      }, 250);
    };
    // observeDeep：嵌套层级（列表项 / 表格单元格 / 代码块里的改动）也要收到，
    // 只挂 `observe` 会漏掉深层编辑。
    truth.observeDeep(onDocChange);
    return () => {
      if (timer) clearTimeout(timer);
      truth.unobserveDeep(onDocChange);
    };
  });

  async function forceSave() {
    if (!wiki || !dirty) return;
    saveState = 'saving';
    try {
      const content = editorRef?.getMarkdown() ?? lastSyncText;
      const res = await updateWikiContent(wiki.id, content);
      const wid = wiki.id;
      wiki = res.data;
      dirty = false;
      saveState = 'saved';
      setTimeout(() => (saveState = 'idle'), 2000);
      const v = await listVersions(wid);
      versions = v.data.items;
      versionsWithContent = false;
    } catch (e) {
      saveState = 'idle';
      toastErr(e, '保存失败');
    }
  }

  // 标题:侧栏里那条要**跟着打字实时变**,但落库不能每个字符发一次请求 ——
  // 本地缓存立刻改(纯内存,不联网,侧栏立刻变),落库防抖 800ms;
  // 失焦 / 切文档 / 组件销毁时立刻补一次,避免没失焦就走了导致丢名字。
  // 与正文的 2s 自动保存同一个思路,只是短一些。
  let titleTimer: ReturnType<typeof setTimeout> | null = null;

  function onTitleInput() {
    if (!wiki) return;
    // 空标题不落库(saveTitle 会 early return),侧栏也就别跟着空 —— 保持上一次的名字
    if (wiki.title.trim()) wikiTree.setDocTitle(wiki.id, wiki.title);
    if (titleTimer) clearTimeout(titleTimer);
    titleTimer = setTimeout(() => void saveTitle(), 800);
  }

  async function saveTitle() {
    if (titleTimer) { clearTimeout(titleTimer); titleTimer = null; }
    // 先把 id / title 取出来再 await:调用方可能紧接着就把 wiki 置空了(切文档 / 卸载)
    const doc = wiki;
    if (!doc || !doc.title.trim()) return;
    const id = doc.id;
    const title = doc.title.trim();
    try {
      await updateWiki(id, { title });
    } catch (e) {
      toastErr(e, '标题保存失败');
      // 落库失败:侧栏那份本地改名可能是假的,拉回来对齐
      await wikiTree.reloadDocs();
    }
  }

  async function onExport() {
    if (!wiki) return;
    try {
      const blob = await exportWiki(wiki.id);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${wiki.title.trim() || '未命名文档'}.md`;
      a.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      toastErr(e, '导出失败');
    }
  }

  /**
   * 复制公开链接（不登录也能读）。**两条路，地址不同**：
   * - 内置手册 → `/manual/<slug>`（它整本对外，走手册那套多页出口；slug 由后端播种时
   *   写进 `wikis.slug`，**不是**运行时生成的 UUID —— 公开手册是构建期预渲染的静态页，
   *   地址必须构建期可知）；
   * - 普通文档 → `/p/<id>`（只在这篇的可见范围是「公网公开」时才有意义）。
   *
   * ⚠️ 入口只在**真的有公开地址**时显示（见模板）：手册看 `is_builtin`，普通文档看
   *    `visibility === 'internet'`。别的文档复制出来是一个打不开的地址，给了比不给更糟。
   */
  // 图标按钮：复制成功切成对勾，失败切成警示图标（title 里带上地址，仍可手动抄）。
  // 不弹 toast —— 反馈留在按钮上，视线不离开正在看的文档。
  let publicLinkState = $state<'idle' | 'ok' | 'fail'>('idle');
  let publicLinkTimer: ReturnType<typeof setTimeout> | undefined;
  let publicLinkUrl = $state('');
  async function copyPublicLink() {
    if (!wiki) return;
    const url = wiki.is_builtin
      ? `${location.origin}/manual/${wiki.slug ?? ''}`
      : `${location.origin}/p/${wiki.id}`;
    const ok = await copyText(url);
    publicLinkUrl = url;
    publicLinkState = ok ? 'ok' : 'fail';
    clearTimeout(publicLinkTimer);
    publicLinkTimer = setTimeout(() => (publicLinkState = 'idle'), 1600);
  }

  // 工具栏"附件"按钮 → 文件选择器 → 编辑器插入 (图片插 ![名](url), 其他插 [文件名](url))
  let editorRef = $state<WikiEditor | null>(null);
  let attachInput = $state<HTMLInputElement | null>(null);

  // @ 引用浮层负责成员/文档/任务三类混排插入（docs/20），文档链接不再有独立入口。

  // 「@人」**内联自动补全**（2026-10-08 改：之前是弹窗，用户说「浮层应该在输入区域里」）。
  //
  // 交互：在编辑器里敲 `@` → 光标处浮出成员列表；`@` 后面**继续敲的字就是查询词**
  //（不需要另外的搜索框）；↑↓ 选、Enter/Tab 确认、Esc 取消。
  //
  // 状态的唯一来源是编辑器的 `onMentionState` —— 编辑器从「文档 + 光标」推导出 `@查询词`
  // 的区间与视口坐标，这里只负责渲染 + 按键。候选池走 `GET /users/mentionable`
  //（**任何登录用户**可调，只返回 id + 姓名）。
  // ⚠️ 别换回 `getOrgTree()`：那个接口的成员是从**部门归属**推出来的，没分配部门的人
  //    天然不在里面（dev 库实测 21 个账号只覆盖 7 个，连 admin 都 @不到）。
  let mentionState = $state<MentionPopupState | null>(null);
  /** 用户按 Esc 关掉浮层后记住那个 `@` 的位置 ⇒ 只要查询区间没变就不再弹。 */
  let mentionDismissedFrom = $state<number | null>(null);

  /** @ 浮层的统一候选：成员 / 文档 / 任务三类混排（docs/20，2026-10-09）。 */
  type RefCandidate =
    | { kind: 'member'; id: string; name: string }
    | { kind: 'doc'; id: string; title: string; group: string }
    | { kind: 'task'; key: string; title: string };
  let mentionSource = $state<RefCandidate[]>([]);
  let mentionSourceReady = false;
  let mentionSourceBusy = false;
  let mentionActive = $state(0);
  let mentionListEl = $state<HTMLDivElement | null>(null);

  const mentionOpen = $derived(mentionState !== null && mentionState.from !== mentionDismissedFrom);

  const mentionCandidates = $derived.by(() => {
    const kw = (mentionState?.query ?? '').trim().toLowerCase();
    if (!kw) return mentionSource;
    // 三类都按「名字/标题/Key」模糊匹配：成员搜名、文档搜标题、任务搜标题+Key。
    return mentionSource.filter((c) =>
      c.kind === 'member'
        ? c.name.toLowerCase().includes(kw)
        : c.kind === 'doc'
          ? c.title.toLowerCase().includes(kw)
          : c.title.toLowerCase().includes(kw) || c.key.toLowerCase().includes(kw)
    );
  });

  /**
   * 浮层位置：**永远不压住光标所在那一行**。
   *
   * ⚠️⚠️ 翻到上方时必须用 `bottom` 锚定，**不能**用 `top: lineTop - 6 - 估高`：
   *   浮层真实高度随候选数变化（实测 21 人时 276px），拿硬编码常数去估，估小了就会
   *   压住正在输入的那一行 —— 实测 `@` 和刚敲的字被盖住**整行**（真浏览器复现）。
   *   改成 `bottom` 锚定后，底边恒定贴在光标行上方 6px，**与浮层高度无关**。
   *
   * `max-height` 同步给到「那一侧还剩多少空间」，让列表自己滚，避免浮层顶出视口
   * （底边被裁掉时连「↑↓ 选择 · Enter 确认」那行都看不见）。
   */
  const mentionPopStyle = $derived.by(() => {
    const s = mentionState;
    if (!s) return '';
    const GAP = 6;    // 与光标那一行的间距
    const W = 264;    // 与 .mention-pop 的 width 一致
    const MIN = 180;  // 一侧至少要能露出这么多，否则改挂另一侧
    const EDGE = 8;   // 视口边缘留白
    const vh = window.innerHeight;
    const vw = window.innerWidth;
    const spaceBelow = vh - s.bottom - GAP - EDGE;
    const spaceAbove = s.top - GAP - EDGE;
    const left = Math.max(EDGE, Math.min(s.left, Math.max(EDGE, vw - W - EDGE)));
    const below = spaceBelow >= MIN || spaceBelow >= spaceAbove;
    const maxH = Math.max(MIN, below ? spaceBelow : spaceAbove);
    if (below) return `left: ${left}px; top: ${s.bottom + GAP}px; max-height: ${maxH}px;`;
    return `left: ${left}px; bottom: ${vh - s.top + GAP}px; max-height: ${maxH}px;`;
  });

  // —— @ 引用浮层的项目上下文解析 ——
  // ⚠️ 项目文档绝大多数场景是**从左侧文档树点开**的（`/wiki/<id>`，**不带 `?project=`**），
  //    所以不能依赖 URL query；用 `wiki.scope_id`（项目 UUID）判定，project_key 靠
  //    `listAllProjects` 反查（一次拉全、按 id 缓存）。
  let projectKeyById: Map<string, string> | null = null;
  let projectKeyByResolving: Promise<void> | null = null;
  async function resolveProjectKey(scopeId: string): Promise<string | null> {
    if (!projectKeyById && !projectKeyByResolving) {
      projectKeyByResolving = (async () => {
        const map = new Map<string, string>();
        try {
          for (const p of await listAllProjects()) map.set(p.id, p.project_key);
        } catch { /* 拉不到就退化成空映射，@ 浮层回到非项目分支 */ }
        projectKeyById = map;
      })();
    }
    await projectKeyByResolving;
    const map = projectKeyById;
    return map ? (map.get(scopeId) ?? null) : null;
  }

  async function ensureMentionSource() {
    if (mentionSourceReady || mentionSourceBusy) return;
    mentionSourceBusy = true;
    try {
      // 三类候选按「当前文档的所属范围」分流（docs/20，2026-10-09）：
      //  · **项目文档** —— 成员/文档/任务都收窄到**本项目**：项目成员、本项目文档、本项目任务。
      //  · **非项目文档** —— 没有项目上下文：成员 = 全部可 @ 人，文档 = 我全部能读的，无任务。
      //
      // ⚠️ 为什么项目文档要收窄：@ 的语义是「在当前上下文里引用」，项目文档里引成员/文档/任务
      //    就该是项目的成员/文档/任务，跨项目混进来反而难选、还容易选错。任务本来就只有项目有。
      const scopeId = wiki?.scope === 'project' ? (wiki.scope_id ?? null) : null;
      const projectKey = scopeId ? await resolveProjectKey(scopeId) : null;
      const isProject = !!projectKey;

      interface MemberLike { user_id: string; display_name: string; revoked_at: string | null; is_active: boolean }
      const memberList: Extract<RefCandidate, { kind: 'member' }>[] = [];
      let docList: RefCandidate[] = [];
      const taskList: RefCandidate[] = [];

      if (isProject && projectKey) {
        // —— 项目文档：本项目成员 / 本项目文档 / 本项目任务 ——
        const [members, docs, tasks] = await Promise.all([
          listProjectMembers(projectKey).catch(() => null),
          Promise.all([listWikis('project', scopeId), listAllProjects().catch(() => [])]).catch(() => null),
          listAllProjectTasks(projectKey).catch(() => [] as TaskView[])
        ]);
        // ⚠️ `m.revoked_at` 和 `!m.is_active` **不是多余的**：`GET /projects/{key}/members`
        // 原样返回（含已撤销、已停用），漏掉就会把它们列进 @ 候选 —— chip 插得进去，
        // 但后端 `notify_doc_mention` 会按读权限把已撤销的人滤掉，结果就是「@ 了却没通知」;
        // 已停用的账号也没法登录，@ 了同样意义不大。与 `activeMembers` 同一口径。
        for (const m of (members?.data?.items ?? []) as MemberLike[]) {
          if (m.revoked_at || !m.is_active) continue;
          memberList.push({ kind: 'member', id: m.user_id, name: m.display_name });
        }
        if (docs) {
          const [projectDocs, projects] = docs;
          const projectName = new Map((projects as { id: string; name: string }[]).map((p) => [p.id, p.name]));
          // ⚠️ 排除**当前这一篇**（docs/15 §9.2 要求「排除自己」）：给自己插自链接没有意义，
          // 而且 `list_backlinks` 又把自引用排除掉 ⇒ 它会在反链面板里**静默消失**。
          docList = (projectDocs.data as WikiView[])
            .filter((d) => d.id !== wikiId)
            .map((d: WikiView): RefCandidate => ({
              kind: 'doc',
              id: d.id,
              title: d.title,
              group: projectName.get(d.scope_id ?? '') ?? '本项目'
            }));
        }
        for (const t of tasks) {
          if (t.task_key) taskList.push({ kind: 'task', key: t.task_key, title: t.title });
        }
      } else {
        // —— 非项目文档：全部可 @ 人 / 我全部能读的文档（复用旧三趟口径），无任务 ——
        const [people, docs] = await Promise.all([
          listMentionableUsers().catch(() => null),
          Promise.all([listWikis('global'), listWikis('department'), listWikis('project'), listAllProjects().catch(() => [])])
            .catch(() => null)
        ]);
        if (people && people.data.items) {
          for (const u of people.data.items) memberList.push({ kind: 'member', id: u.id, name: u.display_name });
        }
        if (docs) {
          const [personal, dept, project, projects] = docs;
          const projectName = new Map((projects as { id: string; name: string }[]).map((p) => [p.id, p.name]));
          // ⚠️ 每个来源各自排除**当前这一篇**（docs/15 §9.2「排除自己」）：自链接没有意义，
          // 且 `list_backlinks` 排除自引用 ⇒ 插了也会在反链面板里静默消失。
          // ⚠️ 必须在 `.map` **之前**过滤（此时 `d` 还是 `WikiView`）：`.map` 之后是
          // `RefCandidate` 联合类型，`task` 分支没有 `id` ⇒ `svelte-check` 报
          // 「Property 'id' does not exist on type 'RefCandidate'」。
          const notSelf = (d: WikiView) => d.id !== wikiId;
          docList = [
            ...(personal.data as WikiView[]).filter((d) => !d.is_builtin && notSelf(d)).map((d): RefCandidate => ({ kind: 'doc', id: d.id, title: d.title, group: '个人' })),
            ...(dept.data as WikiView[]).filter(notSelf).map((d): RefCandidate => ({ kind: 'doc', id: d.id, title: d.title, group: d.scope_name ?? '部门' })),
            ...(project.data as WikiView[]).filter(notSelf).map((d): RefCandidate => ({ kind: 'doc', id: d.id, title: d.title, group: projectName.get(d.scope_id ?? '') ?? '项目' })),
            ...(personal.data as WikiView[]).filter((d) => d.is_builtin && notSelf(d)).map((d): RefCandidate => ({ kind: 'doc', id: d.id, title: d.title, group: '使用手册' }))
          ];
        }
      }

      // 成员按中文习惯重排（后端 en_US.utf8 collation 会按码点排），文档/任务保持接口顺序。
      memberList.sort((a, b) => a.name.localeCompare(b.name, 'zh'));
      mentionSource = [...memberList, ...docList, ...taskList];
      // 兜底：后端没起来时 members/mentionable 接口 405 → 退回 org-tree（管理员可用）。
      if (mentionSource.length === 0) {
        try {
          const res = await getOrgTree();
          const seen = new Set<string>();
          for (const m of res.data.members as OrgTreeMember[]) {
            if (!m.is_active || seen.has(m.user_id)) continue;
            seen.add(m.user_id);
            mentionSource.push({ kind: 'member', id: m.user_id, name: m.display_name });
          }
          mentionSource.sort((a, b) => (a.kind === 'member' && b.kind === 'member' ? a.name.localeCompare(b.name, 'zh') : 0));
        } catch (inner) {
          toastErr(inner, '人员列表加载失败');
        }
      }
    } catch (e) {
      toastErr(e, '引用列表加载失败');
    } finally {
      mentionSourceBusy = false;
      // ⚠️ 成败都置 true：不置的话每敲一个字都会重试一次（后端没起来时会打成请求风暴）。
      mentionSourceReady = true;
    }
  }

  function onMentionState(s: MentionPopupState | null) {
    if (!s) {
      // 光标离开了那段 `@查询词`（或编辑器失焦）⇒ 解除「已忽略」。
      mentionDismissedFrom = null;
      mentionState = null;
      return;
    }
    if (mentionDismissedFrom !== null && mentionDismissedFrom !== s.from) mentionDismissedFrom = null;
    const prev = mentionState;
    mentionState = s;
    // 换了那个 `@`、或者查询词变了 ⇒ 高亮回到第一项。
    if (!prev || prev.from !== s.from || prev.query !== s.query) mentionActive = 0;
    void ensureMentionSource();
  }

  /**
   * 浮层开着时的键盘导航。
   *
   * ⚠️ 为什么挂在 `document` 的**捕获阶段**、而不是交给编辑器的 `props.handleKeyDown`：
   *    ProseMirror 的 `someProp` 按**插件注册顺序**取第一个返回非 undefined 的，而编辑器的
   *    插件都注册在 Crepe 自带插件**之后** ⇒ 在列表项里按 Enter（想确认人选）会先被列表
   *    插件吃掉、变成「新建列表项」。挂 document 捕获阶段一定先拿到键。
   * ⚠️ `isComposing` 必须放过：中文输入法用 Enter / 方向键在候选框里选字，拦了就选不了字。
   */
  function handleMentionKey(e: KeyboardEvent) {
    if (e.isComposing) return;
    const total = mentionCandidates.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      if (!total) return;
      e.preventDefault();
      e.stopPropagation();
      mentionActive = e.key === 'ArrowDown' ? (mentionActive + 1) % total : (mentionActive - 1 + total) % total;
      return;
    }
    if (e.key === 'Enter' || e.key === 'Tab') {
      const user = mentionCandidates[mentionActive];
      if (!user) return;
      e.preventDefault();
      e.stopPropagation();
      pickMention(user);
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      mentionDismissedFrom = mentionState?.from ?? null;
    }
  }

  // 浮层开着才挂监听器。⚠️ 用 `untrack` 读内部状态：不然每敲一个字都会重新挂一遍。
  $effect(() => {
    if (!mentionOpen) return;
    const onKey = (e: KeyboardEvent) => untrack(() => handleMentionKey(e));
    document.addEventListener('keydown', onKey, true);
    return () => document.removeEventListener('keydown', onKey, true);
  });

  // 高亮项始终滚进可视区（候选人比浮层高时）。
  $effect(() => {
    if (!mentionOpen) return;
    const el = mentionListEl?.querySelector<HTMLElement>(`[data-idx="${mentionActive}"]`);
    el?.scrollIntoView({ block: 'nearest' });
  });

  function pickMention(candidate: RefCandidate) {
    const range = mentionState ? { from: mentionState.from, to: mentionState.to } : null;
    mentionState = null;
    mentionDismissedFrom = null;
    if (candidate.kind === 'member') {
      editorRef?.insertMention({ id: candidate.id, name: candidate.name }, range);
    } else if (candidate.kind === 'doc') {
      editorRef?.insertDocLink({ id: candidate.id, title: candidate.title }, range);
    } else if (candidate.kind === 'task') {
      // 任务引用（2026-10-09 改口径，docs/20 §3.3）：`@` **只做引用** —— 正文里插一行，
      // **不建 `task_wiki_links`**。「引用」（我提了一下某个已有任务）和「关联」
      // （这个任务出自这篇文档）是两件事，见 docs/15 §8。
      // ⚠️ `insertedTaskLinks` 记一笔，给后续的 `loadTaskLinks` 用；再**就地**把底部那条
      //    摘掉 —— 若这个任务本来已被关联（底部有条目），正文里插了它就该从底部消失，
      //    否则同一任务在正文和底部各出现一次。就地过滤是为了**不等刷新**也立刻生效
      //    （`@` 这条路已不再调 `loadTaskLinks`）。
      insertedTaskLinks.set(candidate.key, Date.now());
      editorRef?.insertTaskLink({ key: candidate.key, title: candidate.title }, range);
      taskLinks = taskLinks.filter((l) => l.task_key !== candidate.key);
    }
  }

  // 在文档里「新建任务」（2026-10-09 改口径，docs/20 §3.3b）：
  // **独立入口** —— 底部「关联任务」区块右上角一个按钮，**不往正文写任何东西**。
  // ⚠️ 按钮唤起的是**现成的「新建任务」弹窗**（`TaskCreateModal`，列表 / 看板 / 时间线 / 日历
  //    四个视图共用同一个），字段（周期 / 状态 / 负责人 / 附件…）全交给它 ——
  //    新建任务要填**多个值**，行内塞不下。
  //    （2026-10-09 曾做成行内「输入框 + 周期下拉 + 按钮」，因太挤太丑被否掉。）
  // ⚠️ 仅项目文档（非项目文档没有项目上下文，建不了任务）。
  let showDocTaskCreate = $state(false);
  let docTaskProjectKey = $state('');
  let docTaskResolving = $state(false);

  /** 底部入口用的项目 key：URL 的 `?project=` 优先；没有就按 `wiki.scope_id` 反查。
   *  ⚠️ 项目文档**常从左侧文档树点开**（`/wiki/<id>`，不带 `?project=`）—— 只认 URL query
   *  会让这个入口在常见路径下**静默什么都不做**（`projectKey` 为空 ⇒ 早返回）。 */
  async function docProjectKey(): Promise<string> {
    if (projectKey) return projectKey;
    const scopeId = wiki?.scope === 'project' ? (wiki.scope_id ?? null) : null;
    return scopeId ? ((await resolveProjectKey(scopeId)) ?? '') : '';
  }

  /** 打开弹窗前**必须先解析出 project_key** —— 弹窗首次打开时就用它拉周期 / 状态 / 成员下拉。 */
  async function openDocTaskCreate() {
    if (docTaskResolving) return;
    docTaskResolving = true;
    try {
      const key = await docProjectKey();
      if (!key) {
        toast.error('无法定位所属项目，新建任务失败');
        return;
      }
      docTaskProjectKey = key;
      showDocTaskCreate = true;
    } finally {
      docTaskResolving = false;
    }
  }

  /** 弹窗建完任务后的收尾：把新任务**关联到本文档**。
   *  ⚠️ 这一步才是「关联」（落 `task_wiki_links`）—— 与 `@` 的「引用」是两条路，见 docs/20 §3.3b。 */
  async function onDocTaskCreated(task: TaskView) {
    showDocTaskCreate = false;
    try {
      await addTaskWikiLink(task.task_key, wikiId);
      await loadTaskLinks(wikiId);
    } catch (e) {
      toastErr(e, '任务已创建，但关联到本文档失败');
    }
  }

  /** 解绑一条「关联任务」（docs/20 §3.3「删了这任务条目也取消关联」）。
   *  ⚠️ 与任务详情页的 `unlinkWiki` 同口径：**不弹确认**，直接解绑。 */
  async function unlinkTaskLink(link: WikiTaskLinkView) {
    try {
      await removeTaskWikiLink(link.task_key, wikiId);
      taskLinks = taskLinks.filter((item) => item.link_id !== link.link_id);
    } catch (e) {
      toastErr(e, '解除关联失败');
    }
  }

  function onAttachPicked(e: Event) {
    const input = e.target as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    if (files.length) void editorRef?.insertFiles(files);
    input.value = '';
  }

  function onTitleKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      // Notion 风格:标题回车 → 焦点跳到正文编辑器开头 (而不是让 input blur 失焦)
      const pm = document.querySelector<HTMLElement>('.editor-body .ProseMirror');
      if (pm) {
        pm.focus();
        // ProseMirror 是 contenteditable, 用 Selection 把光标放到第一个 paragraph 末尾
        const firstP = pm.querySelector('p, h1, h2, h3, h4, h5, h6, ul, ol');
        const sel = window.getSelection();
        if (sel) {
          sel.removeAllRanges();
          const range = document.createRange();
          if (firstP && firstP.lastChild) {
            range.setStartAfter(firstP.lastChild);
            range.collapse(true);
          } else {
            range.selectNodeContents(pm);
            range.collapse(true);
          }
          sel.addRange(range);
        }
      }
    }
  }

  async function handleKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key === 's') {
      e.preventDefault();
      await forceSave();
    }
  }

  function beforeUnloadHandler(e: BeforeUnloadEvent) {
    if (dirty) { e.preventDefault(); e.returnValue = ''; }
  }

  /**
   * 告诉侧栏树「当前打开的是哪一篇」—— 它会把侧栏**展开到这一篇**。
   * 否则刷新页面 / 直接打开 /wiki/{id} 链接时,那篇文档藏在收起的部门或目录里,看不见。
   * `wiki` 本身已经带着 scope / scope_id / folder_id,不用额外请求。
   */
  $effect(() => {
    wikiTree.setActiveDoc(wiki);
  });

  onMount(() => {
    window.addEventListener('keydown', handleKeydown);
    window.addEventListener('beforeunload', beforeUnloadHandler);
  });
  onDestroy(() => {
    // 侧栏树不再需要「展开到当前文档」了
    wikiTree.setActiveDoc(null);
    // 还没落库的标题先发出去(卸载不会触发 blur)
    if (titleTimer) void saveTitle();
    window.removeEventListener('keydown', handleKeydown);
    window.removeEventListener('beforeunload', beforeUnloadHandler);
    provider?.disconnect();
    ydoc?.destroy();
  });

  function goBack() {
    if (embed) return; // 沉浸模式没有"外面"可回,跳走等于把 iframe 导航丢
    if (projectKey) goto(`/projects/${encodeURIComponent(projectKey)}/wiki`);
    else if (wiki?.scope === 'global' || wiki?.scope === 'department') goto('/wiki');
    else history.back();
  }

  // ---------- 授权管理 ----------

  /**
   * 可见范围三档。**三档之间是包含关系**：
   * private 不公开 / public 系统内公开 / internet 公开可访问（不登录也能读）。
   *
   * ⚠️ 选项文案**刻意短**（2026-10-08 用户要求精简）：括号里的解释改由下面那行动态说明承担。
   * ⚠️ 三种 scope 的 `private` 含义不同（个人=仅创建者 / 部门=按部门结构 / 项目=按项目成员），
   *    所以选项文案分开写 —— 同一个下拉在三处说不同的话。
   * ⚠️ 项目文档 2026-10-16 起也有这一栏：可见范围只放宽「读」，写权限恒由项目成员决定。
   */
  const VISIBILITY_OPTIONS = $derived(
    wiki?.scope === 'department'
      ? [
          { value: 'private', label: '按部门结构' },
          { value: 'public', label: '系统内公开' },
          { value: 'internet', label: '公开可访问' }
        ]
      : wiki?.scope === 'project'
        ? [
            { value: 'private', label: '按项目成员' },
            { value: 'public', label: '系统内公开' },
            { value: 'internet', label: '公开可访问' }
          ]
        : [
            { value: 'private', label: '仅自己可见' },
            { value: 'public', label: '系统内公开' },
            { value: 'internet', label: '公开可访问' }
          ]
  );

  const VISIBILITY_TOAST: Record<string, string> = {
    private: '已恢复默认可见范围',
    public: '已系统内公开',
    internet: '已公开可访问，未登录的人也能读'
  };

  /**
   * 「额外授权」列表为空时那句说明。
   *
   * ⚠️ 必须跟着**当前可见范围**走（2026-10-08 改）。原来只按 scope 分支 ⇒ 把可见范围设成
   *    「系统内公开」时，下面还写着「目前仅创建者可见」，说反了。
   * ⚠️ 只服务 `global` / `department`：项目文档的「额外授权」段是提示文案（不支持文档级
   *    授权），不会渲染 `GrantEditor`，这个函数也就到不了 project 分支。
   */
  function emptyGrantHint(w: WikiDetailView): string {
    if (w.visibility === 'internet') return '还没有额外授权，现在公网公开，任何人都能读';
    if (w.visibility === 'public') return '还没有额外授权，现在所有登录用户都能读';
    return w.scope === 'department'
      ? '还没有额外授权，按部门结构可见'
      : '还没有额外授权，目前仅创建者可见';
  }

  // 原来从原生下拉的 event.target 里取值;换成 Dropdown 后没有 target,直接收值。
  async function onVisibilityChange(value: string) {
    const v = value as WikiVisibility;
    if (!wiki || v === wiki.visibility) return;
    try {
      const res = await updateWiki(wiki.id, { visibility: v });
      wiki = { ...wiki, visibility: res.data.visibility };
      toast.success(VISIBILITY_TOAST[v] ?? '可见范围已更新');
    } catch (err) {
      toastErr(err, '可见范围修改失败');
    }
  }

  // 关联任务(docs/15)：以反链接形式在正文底部展示（2026-10-08 从右侧抽屉改为文档底部区块）。
  // 去重（2026-10-09 docs/20 P0）：**正文里已引用过的任务，底部不再重复列** ——
  // 正文是作者显式摆放、更靠前的位置；底部反链接只兜「从任务侧关联、正文未体现」的那些，
  // 避免「正文引一行、底部又列一行」的噪音。正文引用的判据是 `/tasks/<key>` 链接（行内 chip）。
  let taskLinks = $state<WikiTaskLinkView[]>([]);

  /** 从正文 markdown 提取「任务引用」的任务 key 集合（只认 `/tasks/<key>` 链接）。 */
  function taskLinkKeysInDoc(): Set<string> {
    const keys = new Set<string>();
    // ⚠️ 带 `i` 且 key **归一成大写**：`isTaskLinkHref`（`TASK_LINK_RE`）是大小写不敏感的
    // ⇒ 小写 `/tasks/alt6-12` 同样会被渲染成任务 chip；而这里要和 `link.task_key`（大写）比，
    // 不归一就会漏掉、底部「关联任务」重复列一条。
    // ⚠️ 前缀上限 32 + 允许短横线，与 `WikiEditor` 的 `TASK_LINK_RE` **保持一致**
    //    （写小了 ⇒ 正文里的任务引用认不出来 ⇒ 底部「关联任务」重复列一条）。
    const re = /\]\(\/tasks\/([A-Z0-9-]{1,32}-\d{1,6})\)/gi;
    for (const m of lastSyncText.matchAll(re)) keys.add(m[1].toUpperCase());
    return keys;
  }

  /** 本次会话内刚插入过任务引用的 key → 插入时刻（`Date.now()`）。
      编辑器事务派发是异步的，`markdownUpdated` 还有 **200ms 防抖** ⇒ 刚插入时
      `lastSyncText` 可能还没含新引用。去重必须叠加这个即时集合，否则底部会闪一下刚插入的那条。
      ⚠️ 用**时间戳**而不是裸 `Set`：`loadTaskLinks` 的收敛要靠「插入多久了」来区分
      「编辑器还没上报」和「用户真删了」—— 只存 key 是分不出来的（2026-10-09 修）。 */
  const insertedTaskLinks = new Map<string, number>();

  /** 即时集合的宽限期：比 `markdownUpdated` 的 200ms 防抖宽裕一档即可。 */
  const INSERTED_GRACE_MS = 1500;

  async function loadTaskLinks(id: string) {
    try {
      const all = (await listWikiTaskLinks(id)).data;
      const inDoc = taskLinkKeysInDoc();
      // 收敛：把即时集合里的 key 分三种 ——
      //   ① 正文里已有（`inDoc`）⇒ 保护继续，不用管；
      //   ② 刚插入、还没过宽限期 ⇒ **编辑器还没上报**，按「正文里有」处理（**别清**！）；
      //   ③ 过了宽限期且正文里没有 ⇒ 用户真把引用删了 ⇒ 清掉，底部恢复显示。
      // ⚠️ 早先只写 `if (!inDoc.has(k)) delete` ⇒ 把 ② 误判成 ③（200ms 防抖窗口内），
      //    去重当场失效、底部多出一条。这就是 2026-10-09 修的根因。
      const now = Date.now();
      for (const [k, at] of [...insertedTaskLinks]) {
        if (inDoc.has(k)) continue;
        if (now - at < INSERTED_GRACE_MS) inDoc.add(k);
        else insertedTaskLinks.delete(k);
      }
      taskLinks = all.filter((link) => link.source === 'handoff' || !inDoc.has(link.task_key));
    } catch { /* 非项目文档或取不到时静默：底部块不渲染即可 */ }
  }

  async function openGrants() {
    showGrants = true;
    // 项目文档不支持文档级授权（后端 `require_grant_manager` 对 project scope 返回 400），
    // 抽屉里那段已换成提示，这里别去拉一个注定失败的列表。
    if (wiki?.scope === 'project') return;
    try {
      grants = (await listGrants(wikiId)).data;
    } catch (e) {
      toastErr(e, '加载授权列表失败');
    }
  }

  /** 供 `GrantEditor` 调用。返回 `true` = 授权成功 —— 组件据此清空账号输入框。 */
  async function onAddGrant(input: GrantInput): Promise<boolean> {
    if (grantSubmitting) return false;
    grantSubmitting = true;
    try {
      const res = await addGrant(wikiId, input);
      // upsert 语义：同 grantee 覆盖旧条目。继承来的那些（source='folder'）不参与去重，
      // 否则会把自己从「继承自目录」那一段里挤掉。
      grants = [
        ...grants.filter(
          (g) => g.source === 'folder' || !(g.grantee_type === res.data.grantee_type && g.grantee_id === res.data.grantee_id)
        ),
        res.data
      ];
      toast.success('已授权');
      return true;
    } catch (e) {
      toastErr(e, '授权失败');
      return false;
    } finally {
      grantSubmitting = false;
    }
  }

  async function onRevokeGrant(g: GrantRow) {
    try {
      await revokeGrant(wikiId, g.id);
      grants = grants.filter((x) => x.id !== g.id);
      toast.success('已收回');
    } catch (e) {
      toastErr(e, '收回失败');
    }
  }

async function onBookmark() {
    if (!wiki) return;
    try {
      await createBookmark(wiki.id, newBookmarkMsg.trim() || undefined);
      // ⚠️ 不能把 `res.data` 直接 unshift 进列表：书签接口**不带正文**（`markdown` 是 undefined），
      //    塞进去会让它自己和它下面那一版的差异都算不出来（`comparable: false`）。
      //    而且它可能只是把已有的 auto_snapshot 就地升级成 bookmark，本地拼不出来，重拉最稳。
      versions = (await listVersions(wiki.id)).data.items;
      versionsWithContent = false;
      newBookmarkMsg = '';
      toast.success('书签已标记');
    } catch (e) {
      toastErr(e, '标记失败');
    }
  }

  async function onRestore(v: WikiVersionView) {
    if (!(await confirmDialog({
      title: '回滚版本',
      message: `确定回滚到 v${v.version_number} (${v.kind === 'bookmark' ? '书签' : v.kind === 'rollback' ? '回滚' : '自动快照'}) 吗？当前未保存的内容会丢失。`,

      confirmLabel: '回滚',
      danger: true,
    }))) return;
    try {
      const res = await restoreVersion(wikiId, v.id);
      wiki = wiki ? { ...wiki, version: res.data.new_version } : wiki;
      versions = (await listVersions(wikiId)).data.items;
      versionsWithContent = false;
      toast.success(`已回滚到 v${v.version_number}，新版本号 v${res.data.new_version}`);
      const fresh = await getWiki(wikiId);
      wiki = fresh.data;
      // 用后端返回的 markdown 原文当种子 (content_ast 是有损派生视图, 会丢链接/图片语法)
      const seed = res.data.markdown;
      // 整段替换编辑真源 (经 ySync 广播到所有端, 镜像 Y.Text 随 markdownUpdated 自动对齐)
      editorRef?.replaceContent(seed || '');
      lastSyncText = editorRef?.getMarkdown() ?? (seed || '');
    } catch (e) {
      toastErr(e, '回滚失败');
    }
  }

  function kindLabel(k: WikiVersionView['kind']) {
    return k === 'bookmark' ? '书签' : k === 'rollback' ? '回滚' : '自动快照';
  }

  // ── 版本差异 ────────────────────────────────────────────────────────────────
  // 用户原来的问题：抽屉里只有版本号 / 类型 / 时间，看不出「这一版改了什么」，
  // 也就无从判断该回退到哪一版。下面把每版跟**它下面那一行**（上一版）比一遍。
  // ⚠️ 是「相邻两行」而不是 `version_number - 1`：版本号在协作落库时每次都 +1，
  //    但只有自动快照 / 书签 / 回滚才留档，号是跳的（详见 version-changes.ts 的注释）。
  const versionChanges = $derived.by<VersionChange[]>(() => changesAgainstPrevious(versions));

  /** 被对比的那一版在列表里的位置（-1 = 不在列表里）。 */
  function versionIndex(id: string) {
    return versions.findIndex((v) => v.id === id);
  }

  /** 列表里有没有比它更早的一版 —— 没有就只能「与当前版本比」。 */
  const diffHasPrevious = $derived.by(() => {
    const target = diffTarget;
    if (!target) return false;
    const i = versionIndex(target.id);
    return i >= 0 && i + 1 < versions.length;
  });

  /**
   * 对比的基准。默认是上一版；切到「当前版本」时用编辑器里的实时正文
   * （`wiki.markdown` 是打开文档那一刻的，编辑过就过时了）。
   */
  const diffBase = $derived.by(() => {
    const target = diffTarget;
    if (!target) return null;
    if (!diffAgainstCurrent && diffHasPrevious) return versions[versionIndex(target.id) + 1];
    return currentVersion(editorRef?.getMarkdown() ?? wiki?.markdown ?? '');
  });

  const diffChange = $derived.by(() => (diffTarget ? changeAgainst(diffBase, diffTarget) : null));

  /** 弹窗副标题里那句「对比 XXX」。 */
  const diffBaseLabel = $derived.by(() => {
    if (!diffAgainstCurrent) {
      const i = diffTarget ? versionIndex(diffTarget.id) : -1;
      const base = i >= 0 ? versions[i + 1] : undefined;
      if (base) return `第 ${base.version_number} 版`;
    }
    return '编辑器里的当前正文';
  });

  // ── 逐行作者（「这一行是谁写的」） ─────────────────────────────────────────
  // 后端把每一版的逐行作者（RLE）跟正文一起发过来；对位与解码在
  // `version-change-authors.ts` 里（纯逻辑、有单测）。
  // ⚠️ 只有**本次升级之后**产生的版本才有这份数据 —— 快照存的是纯文本、文本里没有作者，
  //    旧版本补不回来。没有的时候整列不渲染，改为一句话说明（见 diffHasAuthors）。
  const diffAuthored = $derived.by(() => {
    const change = diffChange;
    if (!change?.comparable) return [];
    // 长度对不上就整份作废（返回 null）—— 错位的标注比没有标注更坏。
    const base = decodeLineAuthors(diffBase?.line_authors, lineCount(diffBase?.markdown ?? ''));
    const target = decodeLineAuthors(diffTarget?.line_authors, lineCount(diffTarget?.markdown ?? ''));
    return attachAuthors(change.lines, lineAuthorsForDiff(change.lines, base, target));
  });

  /**
   * 折叠掉远离改动的上下文，否则长文档一打开就是上千行。
   * 作者是挂在**行对象**上的，折叠只做筛选、不重建对象 ⇒ 作者跟着自己那一行走。
   */
  const diffRows = $derived.by(() => (diffAuthored.length ? collapseContext(diffAuthored, 2) : []));

  /** 两侧的人名合起来（后端只解析了各自 RLE 里出现过的 id）。 */
  const diffAuthorNames = $derived.by<Record<string, string>>(() => ({
    ...(diffBase?.author_names ?? {}),
    ...(diffTarget?.author_names ?? {}),
  }));

  /** 一行都标不出来就别留一列空「—」，改成说明「为什么没有」。 */
  const diffHasAuthors = $derived.by(() => hasAnyAuthor(diffAuthored));

  /** 行作者的完整时间，放 `title`（列宽有限，格子里只写月-日）。 */
  function authorTitle(author: LineAuthor | null): string | undefined {
    const t = authorTime(author);
    return t ? formatDateTime(t) : undefined;
  }

  /** 行作者的时间，只到「月-日」。 */
  function authorShortDate(author: LineAuthor | null): string {
    const t = authorTime(author);
    return t ? `${t.getMonth() + 1}-${t.getDate()}` : '';
  }

  /** 混比时「素」的是哪一侧（界面要指明，别让用户以为差异是自己改的）。 */
  const diffMixedSide = $derived.by(() => {
    if (!diffChange?.mixedFidelity) return '';
    return diffBase?.content_source === 'reconstructed' ? '作为对比基准的那一版' : '这一版';
  });

  function openDiff(v: WikiVersionView) {
    diffTarget = v;
    // 最旧那一版没有上一版可比 ⇒ 直接落到「与当前版本比」，别让用户点开一片空
    const i = versionIndex(v.id);
    diffAgainstCurrent = !(i >= 0 && i + 1 < versions.length);
  }

  /** 「查看变更」入口：列表默认不带正文（轻量），这里按需拉一次带正文的版本列表再开 diff。 */
  async function openDiffWithContent(v: WikiVersionView) {
    if (!versionsWithContent) {
      try {
        const res = await listVersions(wiki?.id ?? wikiId, { withContent: true, page_size: 100 });
        versions = res.data.items;
        versionsWithContent = true;
      } catch {
        // 拉正文失败仍允许打开（diff 会退化），不阻塞。
      }
    }
    const fresh = versions.find((x) => x.id === v.id) ?? v;
    openDiff(fresh);
  }

  function closeDiff() {
    diffTarget = null;
    diffAgainstCurrent = false;
  }

  const wsStatusLabel = $derived(
    wsStatus === 'synced' ? '已连接协作'
    : wsStatus === 'connected' || wsStatus === 'connecting' ? '连接中…'
    : wsStatus === 'disconnected' ? '已断开'
    : wsStatus === 'error' ? '连接失败'
    : '离线模式'
  );

  /** 打开全局搜索面板（与顶栏搜索按钮 / 工作台同一入口）。 */
  function openSearchPalette() {
    window.dispatchEvent(new CustomEvent('search-palette:open'));
  }

  type LoadFallback = {
    icon: 'key' | 'log' | 'inbox';
    title: string;
    hint: string;
    actions: { label: string; href?: string; onAction?: () => void }[];
  };

  /**
   * 正文区加载不出来时的整页占位。
   *
   * ⚠️ 后端对「文档不存在」和「你没有读权限」回的是**不同**状态码
   *   （`service::get`：`NotFound → 404`、`!check_user_permission(Read) → 403`），
   *   所以文案要分开 —— 把「没权限」说成「不存在」会让人反复刷新，反过来会让人去申请
   *   一个其实已经删掉的文档的权限。
   */
  const loadFallback = $derived.by((): LoadFallback | null => {
    const e = loadError;
    if (!e) return null;
    const home = { label: '去知识库主页', href: '/wiki' };
    const search = { label: '搜索文档', onAction: openSearchPalette };
    if (e.status === 403) {
      return {
        icon: 'key',
        title: '暂无访问权限',
        hint: '这篇文档没有向你开放。你可以回知识库主页，或搜索其它文档。',
        actions: [search, home]
      };
    }
    if (e.status === 404) {
      return {
        icon: 'log',
        title: '文档不存在或已被删除',
        hint: '它可能已被删除，或者这个地址不对。',
        actions: [home, search]
      };
    }
    return {
      icon: 'inbox',
      title: '文档加载失败',
      hint: e.message || '请稍后重试。',
      actions: [{ label: '重试', onAction: () => void loadDoc(wikiId) }, home]
    };
  });
</script>

<!-- 文档模板下拉的两个 snippet（2026-10-10：把「另存为模板 / 管理模板」收进一个菜单）。
     ⚠️ 触发按钮本身长在 `ActionMenu` 内部（`.am-trigger`），这里只能给**按钮里的内容**：
        「模板」图标 + 一个跟着开合旋转的小箭头（用户 2026-10-10 选的「模板图标 + 箭头」）。 -->
{#snippet templateTrigger({ open }: { open: boolean })}
  <Icon name="template" />
  <span class="tpl-caret" class:open><Icon name="chevron-down" size={11} /></span>
{/snippet}

<!-- 菜单项内容：图标 + 文字。与 `WikiTreeNav` 的 `menuItem` 同一套写法。
     ⚠️ 图标**不写死颜色**：非危险项走 `.menu-glyph` 的 muted，危险项跟着 `.am-item.danger` 的红走。 -->
{#snippet templateMenuItem({ action }: { action: { value: string; label?: string } })}
  <span class="menu-glyph">
    {#if action.value === 'save'}<Icon name="bookmark" size={14} />
    {:else}<Icon name="settings" size={14} />{/if}
  </span>
  <span>{action.label}</span>
{/snippet}

<div class="editor-page">
  <header class="editor-topbar">
    <!-- 沉浸式（助手端 iframe）整条面包屑都不要：之前只藏了「文档」链接，
         "/" + 标题仍留在顶栏，和下面的 doc-title 重复。留一个空 .crumbs 占位，
         让右侧操作区仍靠 justify-content: space-between 贴到最右。 -->
    {#if !embed}
      <div class="crumbs">
        <button class="crumb-link" onclick={goBack}>文档</button>
        {#if wiki}
          <span class="crumb-sep">/</span>
          <span class="crumb-current">{wiki.title}</span>
        {:else if loading}
          <span class="crumb-sep">/</span>
          <span class="crumb-current">…</span>
        {/if}
        {#if wiki?.scope === 'department'}
          <span class="scope-pill dept">{wiki.scope_name ?? '部门文档'}</span>
        {:else if wiki?.scope === 'global' && wiki.visibility === 'public'}
          <span class="scope-pill public">公开</span>
        {/if}
      </div>
    {:else}
      <div class="crumbs"></div>
    {/if}
    <div class="topbar-right">
      {#if wiki && !embed}
        <span class="meta">v{wiki.version} · {formatDateTime(wiki.last_modified_at)}</span>
        {#if dirty}
          <span class="save-hint dirty">未保存</span>
        {:else if saveState === 'saving'}
          <span class="save-hint">保存中…</span>
        {:else if saveState === 'saved'}
          <span class="save-hint saved">已保存</span>
        {/if}
      {/if}
      {#if wiki}
        <span
          class="conn"
          class:conn-synced={wsStatus === 'synced'}
          class:conn-pending={wsStatus === 'connected' || wsStatus === 'connecting'}
          class:conn-warn={wsStatus === 'disconnected' || wsStatus === 'offline'}
          class:conn-error={wsStatus === 'error'}
          title={wsError || wsStatusLabel}
        >
          <span class="conn-dot"></span>{wsStatusLabel}
        </span>
      {/if}
      <!-- 顶栏动作：纯图标按钮（.btn-sm.icon-btn = 24×24，全局已有）。文字进 title + aria-label。
           开态用仓库既有的开关约定 `class:btn-muted={!on} class:filter-toggle={on}`
           （components.css 里 .filter-toggle 那条注释就是这么写的），**不要**用 .btn-primary ——
           它在本项目的语义是「页面主操作按钮」，拿来当选中态会读成 CTA。 -->
      {#if wiki}
        {#if writeEnabled}
          <button
            class="btn-sm icon-btn btn-muted"
            type="button"
            onclick={() => attachInput?.click()}
            title="插入图片或文件附件"
            aria-label="插入图片或文件附件"
          >
            <Icon name="attach" />
          </button>
          <input bind:this={attachInput} type="file" multiple hidden onchange={onAttachPicked} />
        {/if}
        <!-- 版本历史在助手端 iframe（embed=1）里也保留：编辑态要能回看/恢复版本，
             窄栏里就这一枚，不挤。公开链接 / 导出 / 模板 / 权限是完整网页才需要的管理动作。 -->
        <button
          class="btn-sm icon-btn"
          class:btn-muted={!showHistory}
          class:filter-toggle={showHistory}
          type="button"
          onclick={() => (showHistory = !showHistory)}
          title="版本历史"
          aria-label="版本历史"
        >
          <Icon name="history" />
        </button>
        {#if !embed}
        {#if wiki?.is_builtin || wiki?.visibility === 'internet'}
          <!-- 只有**真的有公开地址**的文档才给这个入口：内置手册（`/manual/<slug>`）与
               可见范围设成「公网公开」的普通文档（`/p/<id>`）。
               别的文档复制出来是个打不开的地址，给了比不给更糟。 -->
          <button
            class="btn-sm icon-btn btn-muted"
            type="button"
            onclick={copyPublicLink}
            title={publicLinkState === 'fail' ? `复制失败，手动复制：${publicLinkUrl}` : publicLinkState === 'ok' ? '已复制公开链接' : '复制公开链接'}
            aria-label="复制公开链接"
          >
            {#if publicLinkState === 'ok'}
              <Icon name="check" />
            {:else if publicLinkState === 'fail'}
              <Icon name="alert" />
            {:else}
              <Icon name="link" />
            {/if}
          </button>
        {/if}
        <button
          class="btn-sm icon-btn btn-muted"
          type="button"
          onclick={onExport}
          title="导出 Markdown"
          aria-label="导出 Markdown"
        >
          <Icon name="download" />
        </button>
        <!-- 文档模板（docs/20 §7）。顶栏**只留这一个下拉**（2026-10-10 用户拍板）：
               「选择模板」那个图标按钮**去掉了** —— 空文档本来就有「正文还是空的 · 从模板开始」
               那条引导（`.template-hint`，点击同样打开同一个选择弹窗），顶栏再来一个纯属重复。
               ⚠️ 但那条引导**只在正文为空时出现** ⇒ 已经写了内容的文档**没有**套模板的入口了。
                  这是用户明确的取舍，别自作主张加回来；真要用就把「选择模板」作为第三项
                  加进下面这个菜单（`value: 'pick'`），不要再立一个顶栏按钮。
             ⚠️ 「管理模板」是**任何文档都给**的（内置手册 / 只读文档也能管理模板库），
             所以这个下拉常驻在 `{#if wiki}` 里，**不能**收进 `writeEnabled` 的门里。
             「另存为模板」按权限**条件进菜单**（不是置灰）—— 与仓库里「目录权限」同一套做法，
             和后端 `doc_templates::service::can_edit` 对齐：能管的文档才给这一项。 -->
        <ActionMenu
          actions={[
            ...(writeEnabled && !wiki.is_builtin ? [{ value: 'save', label: '另存为模板' }] : []),
            { value: 'manage', label: '管理模板' }
          ]}
          panelWidth={148}
          ariaLabel="文档模板"
          trigger={templateTrigger}
          action={templateMenuItem}
          onselect={(value) => {
            if (value === 'save') saveAsTemplate();
            else showTemplateManager = true;
          }}
        />
        {#if canManageGrants}
          <button
            class="btn-sm icon-btn"
            class:btn-muted={!showGrants}
            class:filter-toggle={showGrants}
            type="button"
            onclick={openGrants}
            title="文档权限"
            aria-label="文档权限"
          >
            <Icon name="key" />
          </button>
        {/if}
        {/if}
      {/if}
      <!-- 这里原本有个 ✕ 关闭按钮,2026-10-01 删掉:它和左上角面包屑的「文档」链接
           做的是同一件事(都是 goBack),在顶栏右侧再放一个纯属冗余。
           注意 `.close-btn` 这个类本身还有用 —— 历史/任务/权限三个抽屉的关闭按钮在用，
           2026-10-02 起与 lib/components/ModalSheet.svelte 那份**逐字一致**（无边框 28×28 + 裸 Icon）。 -->
    </div>
  </header>

  {#if loading}
    <LoadingState label="加载文档…" />
  {:else if wiki}
    <div class="editor-body">
      <input
        class="doc-title"
        bind:value={wiki.title}
        oninput={onTitleInput}
        onblur={saveTitle}
        onkeydown={onTitleKeydown}
        placeholder="未命名文档"
        spellcheck={false}
      />
      <!-- 「新建文档时选模板」的落点。⚠️ 这是**页面**的元素，在编辑器管理的 DOM **之外** ——
           别挪进 <WikiEditor> 里面（往 ProseMirror/Crepe 管的 DOM 写东西会打出无限乒乓，
           见 WikiEditor 文件头的警告）。 -->
      {#if showTemplateHint}
        <button class="template-hint" type="button" onclick={() => (showTemplates = true)}>
          <Icon name="doc" size={14} />
          <span>正文还是空的 · <strong>从模板开始</strong></span>
        </button>
      {/if}
      <div class="editor-cell" class:ws-synced={wsStatus === 'synced'}>
        <WikiEditor
          bind:this={editorRef}
          ydoc={ydoc}
          awareness={provider?.awareness ?? null}
          wikiId={wiki?.id ?? null}
          readonly={!writeEnabled}
          onMarkdownChange={onEditorContent}
          onReady={maybeSeed}
          onImageUpload={async (file) => {
            const res = await uploadWikiImage(file);
            return { url: res.data.url, name: res.data.name };
          }}
          onFileUpload={async (file) => {
            const res = await uploadWikiFile(file);
            return { url: res.data.url, name: res.data.name };
          }}
          onPreviewLink={(t) => (previewTarget = t)}
          onTaskRef={(key) => { if (!embed) void goto(`/tasks/${key}`); }}
          onMentionState={onMentionState}
        />
      </div>

      <!-- 反向链接（docs/15 §8）：哪些文档引用了这篇。
           放在正文**下方**而不是抽屉里 —— 它是「关于这篇的上下文」，不是操作面板；
           没有引用时整块不渲染（不占地方，也不说废话）。
           ⚠️ 后端会逐个来源文档做读权限校验，所以条数天然只含你看得见的文档。 -->
      {#if !embed && backlinks.length > 0}
        <section class="backlinks">
          <h4>被引用于 {backlinks.length} 篇文档</h4>
          <ul>
            {#each backlinks as b (b.source_wiki_id)}
              <li>
                <a
                  href={`/wiki/${b.source_wiki_id}`}
                  onclick={(e) => {
                    e.preventDefault();
                    if (!embed) void goto(`/wiki/${b.source_wiki_id}`);
                  }}
                >
                  <span class="title">{b.title}</span>
                  <small>{formatRelativeTime(b.last_modified_at)}</small>
                </a>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      <!-- 关联任务（docs/20 §3.3，2026-10-09 改口径）：
           **这里是「关联」唯一的展示位**，只放「与本文档绑定、但正文里没有体现」的任务
           （在文档里新建的任务 / 从任务侧挂上来的文档）。
           正文里 `@` 引用的任务**不在这里** —— 那是「引用」，正文里已经有一行。
           ⚠️ 项目文档**常显**（没关联时也要露出「新建任务」入口）；非项目文档整块不渲染。 -->
      {#if !embed && wiki.scope === 'project'}
        <section class="task-links">
          <div class="task-links-head">
            <h4>关联任务{taskLinks.length ? ` · ${taskLinks.length}` : ''}</h4>
            {#if writeEnabled}
              <button
                class="task-new-btn"
                type="button"
                onclick={() => void openDocTaskCreate()}
                disabled={docTaskResolving}
              >
                <Icon name="plus" size={14} />
                <span>新建任务</span>
              </button>
            {/if}
          </div>
          {#if taskLinks.length > 0}
            <ul>
              {#each taskLinks as link (link.link_id)}
                <li class="task-link-item" class:handoff={link.source === 'handoff'}>
                  <a
                    class="task-link-row"
                    href={`/tasks/${link.task_key}`}
                    onclick={(e) => {
                      e.preventDefault();
                      if (!embed) void goto(`/tasks/${link.task_key}`);
                    }}
                  >
                    <span class="task-key mono">{link.task_key}</span>
                    <span class="task-title" title={link.title}>{link.title}</span>
                    <StatusBadge name={link.status_name} category={link.status_category} static />
                    {#if link.source === 'handoff'}
                      <span class="handoff-tag" title="交接单自动关联">交接单 · 第 {link.round_no} 轮</span>
                    {/if}
                  </a>
                  {#if writeEnabled && link.source !== 'handoff'}
                    <button
                      class="task-unlink"
                      type="button"
                      title="解除关联"
                      aria-label={`解除与 ${link.task_key} 的关联`}
                      onclick={() => void unlinkTaskLink(link)}
                    ><Icon name="close" /></button>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}
    </div>
  {:else if loadFallback}
    <div class="load-fallback">
      <EmptyState
        icon={loadFallback.icon}
        title={loadFallback.title}
        hint={loadFallback.hint}
        actions={loadFallback.actions}
        size="lg"
        layout="plain"
      />
    </div>
  {/if}

  <WikiAttachmentPreview target={previewTarget} onClose={() => (previewTarget = null)} />

  <DocTemplatePicker
    open={showTemplates}
    onApply={applyDocTemplate}
    onClose={() => (showTemplates = false)}
  />

  <DocTemplateManager open={showTemplateManager} onClose={() => (showTemplateManager = false)} />

  {#if showHistory && wiki}
    <button type="button" class="drawer-backdrop" transition:fade={drawerFade} onclick={() => (showHistory = false)} aria-label="关闭面板"></button>
    <aside class="drawer" transition:fly={drawerFly}>
      <div class="drawer-head">
        <h3>版本历史</h3>
        <button class="close-btn" type="button" onclick={() => (showHistory = false)} aria-label="关闭">
          <Icon name="close" size={16} />
        </button>
      </div>
      <div class="bookmark-input">
        <input bind:value={newBookmarkMsg} placeholder="书签备注（可选）" />
        <button class="btn btn-primary btn-sm" onclick={onBookmark}>标记</button>
      </div>
      <!-- 版本号是跳的：协作落库每次都 +1，但只有每 5 分钟的快照 / 书签 / 回滚才留档。
           不解释一句，用户会以为「我的版本丢了」。 -->
      <p class="version-hint">
        版本号会随保存跳跃：只有快照、书签和回滚留档。
      </p>
      <ul class="version-list">
        {#each versions as v, i (v.id)}
          {@const change = versionChanges[i]}
          {@const summary = change ? changeSummary(change) : null}
          <li>
            <div class="version-info">
              <span class="version-num">v{v.version_number}</span>
              <span class="kind-pill kind-{v.kind}">{kindLabel(v.kind)}</span>
              {#if v.commit_message}
                <span class="commit-msg">{v.commit_message}</span>
              {/if}
            </div>
            <div class="version-who">
              <!-- 只有「有人点了按钮」的那两类才有真人（书签 / 回滚）。自动快照是后台任务每 5 分钟
                   自己跑的，`created_by` 记的是任务随手挑的一个超管账号 ⇒ 显示人名就是造假，
                   所以这里只显示时间，不显示人。 -->
              <small title={formatDateTime(v.created_at)}>{#if v.kind !== 'auto_snapshot'}{v.created_by_name || '未知用户'} · {/if}{formatRelativeTime(v.created_at)}</small>
              {#if summary}
                <span
                  class="change-badge"
                  class:no-change={!change || !hasChanges(change.stats)}
                  title={change?.mixedFidelity
                    ? '两版正文存储方式不同，显示的差异偏大'
                    : undefined}
                >{summary}</span>
              {/if}
            </div>
            <div class="version-meta">
              <button class="text-button" onclick={() => void openDiffWithContent(v)}>查看变更</button>
              <button class="text-button danger" onclick={() => onRestore(v)}>回滚</button>
            </div>
          </li>
        {:else}
          <li class="empty-versions">暂无版本记录</li>
        {/each}
      </ul>
    </aside>
  {/if}

  <!-- 「@引用」内联自动补全浮层（docs/20）：跟着光标走，**不是弹窗** —— 输入始终在编辑器里，
       `@` 后面敲的字就是查询词；候选**混合三类**：成员 / 文档 / 任务（带类型图标），
       选中按类型插入：成员→@chip，文档→文档链接，任务→任务引用（**只引用、不建关联**）。
       2026-10-09 改口径：在文档里**创建任务**已从本浮层移出，改走底部「关联任务」区块右上角的
       独立入口（`openDocTaskCreate` → 唤起「新建任务」弹窗）。
       `position: fixed` + `coordsAtPos` 给的是视口坐标，两者配套。 -->
  {#if mentionOpen && mentionState}
    <div class="mention-pop" style={mentionPopStyle} role="listbox" aria-label="引用选择">
      <div class="mention-pop-head">
        {#if mentionState.query.trim()}
          <span class="kw">@{mentionState.query.trim()}</span>
        {/if}
        <span class="count">{mentionCandidates.length} 项</span>
      </div>
      <div class="mention-pop-list" bind:this={mentionListEl}>
        {#each mentionCandidates as c, i (c.kind + ':' + (c.kind === 'member' ? c.id : c.kind === 'doc' ? c.id : c.key))}
          <button
            class="mention-pop-row"
            class:active={i === mentionActive}
            data-idx={i}
            type="button"
            tabindex="-1"
            role="option"
            aria-selected={i === mentionActive}
            onmouseenter={() => (mentionActive = i)}
            onfocus={() => (mentionActive = i)}
            onmousedown={(e) => {
              // ⚠️ 必须 `mousedown` + `preventDefault`：用 `click` 的话编辑器会先 blur
              //    （插件收到 blur 就把浮层关了），这一下就点了个空。
              e.preventDefault();
              pickMention(c);
            }}
          >
            <span class="glyph" aria-hidden="true">
              {#if c.kind === 'member'}
                <Icon name="users" />
              {:else if c.kind === 'doc'}
                <Icon name="doc" />
              {:else}
                <Icon name="tasks" />
              {/if}
            </span>
            {#if c.kind === 'task'}
              <span class="ref-key mono" title={c.key}>{c.key}</span>
            {/if}
            <span class="title" title={c.kind === 'member' ? c.name : c.kind === 'doc' ? c.title : c.title}>
              {c.kind === 'member' ? c.name : c.kind === 'doc' ? c.title : c.title}
            </span>
            {#if c.kind === 'doc'}
              <span class="ref-group" title={c.group}>{c.group}</span>
            {/if}
          </button>
        {:else}
          <div class="mention-pop-empty">{mentionSource.length ? '没有匹配的成员、文档或任务' : '正在加载引用…'}</div>
        {/each}
      </div>
      <div class="mention-pop-foot">↑↓ 选择 · Enter 确认 · Esc 取消</div>
    </div>
  {/if}

  <!-- 变更对比：抽屉只有 340px，逐行差异塞不下 ⇒ 走宽弹窗。
       默认「与上一版比」（用户问的是「回退到哪一版合适」，看的是相邻两版的差别），
       也可以切成「与当前版本比」（= 这一版到现在改了多少，回滚会丢掉什么）。 -->
  <ModalSheet
    open={diffTarget !== null}
    width={900}
    title={diffTarget ? `第 ${diffTarget.version_number} 版 · 变更` : '变更'}
    onClose={closeDiff}
    onSubmit={(event) => event.preventDefault()}
  >
    {#snippet body()}
      <div class="diff-toolbar">
        <div class="diff-scope">
          <button
            class="scope-btn"
            class:active={!diffAgainstCurrent}
            type="button"
            disabled={!diffHasPrevious}
            onclick={() => (diffAgainstCurrent = false)}
          >与上一版比</button>
          <button
            class="scope-btn"
            class:active={diffAgainstCurrent}
            type="button"
            onclick={() => (diffAgainstCurrent = true)}
          >与当前版本比</button>
        </div>
        {#if diffChange && diffChange.comparable}
          <span class="diff-stat">
            {#if hasChanges(diffChange.stats)}
              {#if diffChange.stats.added > 0}<span class="stat-add">+{diffChange.stats.added} 行</span>{/if}
              {#if diffChange.stats.removed > 0}<span class="stat-del">−{diffChange.stats.removed} 行</span>{/if}
            {:else}
              <span class="stat-none">内容未变</span>
            {/if}
          </span>
        {:else}
          <span class="diff-stat stat-none">算不出差异</span>
        {/if}
      </div>

      {#if diffTarget}
        <p class="diff-sub">
          {#if diffTarget.kind !== 'auto_snapshot'}{diffTarget.created_by_name} · {/if}{formatDateTime(diffTarget.created_at)} · 对比{diffBaseLabel}
        </p>
      {/if}

      {#if diffChange?.mixedFidelity}
        <p class="diff-note">
          {diffMixedSide}是早期存的，只能从结构化内容重建，格式差异会算成改动
        </p>
      {/if}

      {#if diffChange?.comparable && !diffHasAuthors}
        <!-- 逐行作者是**本次升级之后**才开始记的：快照存的是纯文本、文本里没有作者，
             旧版本（以及旧数据）补不回来。与其留一列空「—」，不如直接说清楚。 -->
        <p class="diff-note">这一版没有逐行作者记录。</p>
      {/if}

      <div class="diff-box" class:with-author={diffHasAuthors}>
        {#each diffRows as row}
          {#if row.type === 'skip'}
            <div class="diff-skip">⋯ 省略 {row.count} 行未改动</div>
          {:else}
            <div class="diff-line diff-{row.type}">
              {#if diffHasAuthors}
                <!-- 谁 + 什么时候。加/改的行取目标版、删的行取基准版（见 version-change-authors.ts）。
                     整列 `user-select: none` —— 复制差异正文时不该把人名一起带走。 -->
                <span class="diff-author" class:unattributed={!row.author?.user} title={authorTitle(row.author)}>
                  {#if row.author?.user}
                    <span class="diff-author-name">{authorName(row.author, diffAuthorNames)}</span>
                    {#if authorShortDate(row.author)}<span class="diff-author-date">{authorShortDate(row.author)}</span>{/if}
                  {:else}
                    未标注
                  {/if}
                </span>
              {/if}
              <span class="diff-sign">{row.type === 'add' ? '+' : row.type === 'del' ? '−' : ''}</span>
              <span class="diff-text">{row.text}</span>
            </div>
          {/if}
        {:else}
          <p class="diff-empty">{diffChange?.comparable ? '两版内容完全相同' : '没有可对比的正文'}</p>
        {/each}
      </div>
    {/snippet}
    {#snippet foot()}
      <button class="btn btn-secondary btn-sm" type="button" onclick={closeDiff}>关闭</button>
    {/snippet}
  </ModalSheet>

  {#if showGrants && wiki}
    <button type="button" class="drawer-backdrop" transition:fade={drawerFade} onclick={() => (showGrants = false)} aria-label="关闭面板"></button>
    <aside class="drawer" transition:fly={drawerFly}>
      <div class="drawer-head">
        <h3>文档权限</h3>
        <button class="close-btn" type="button" onclick={() => (showGrants = false)} aria-label="关闭">
          <Icon name="close" size={16} />
        </button>
      </div>

      <section class="grant-section">
        <h4>默认可见范围</h4>
        <!-- 刻意没有固定的说明行（2026-10-08 删）：档位名 + 下面那行动态说明已经说清。
             原句「对所有人生效的档位，只能放宽，不会收窄。」既与动态说明重复，
             又容易被读成「改这一档永远不会缩小权限」—— 用户就是被它绕住的。
             2026-10-10 起连动态说明行也删了（与其它表单控件说明一致：不直接贴文字）。 -->
        <Dropdown
          value={wiki.visibility}
          options={VISIBILITY_OPTIONS}
          ariaLabel="默认可见范围"
          class="boxed small"
          onselect={(value) => onVisibilityChange(value)}
        />
      </section>

      {#if wiki.scope === 'project'}
        <section class="grant-section">
          <h4>额外授权</h4>
          <p class="grants-hint">项目文档权限在项目「成员」页管理。</p>
        </section>
      {:else}
        <!-- 「添加授权 / 已授权 / 继承自所在目录」三段都在组件里 —— 目录权限用的是同一个控件 -->
        <GrantEditor
          {grants}
          submitting={grantSubmitting}
          addTitle="额外授权"
          emptyHint={emptyGrantHint(wiki)}
          onAdd={onAddGrant}
          onRevoke={onRevokeGrant}
        />
      {/if}
    </aside>
  {/if}

  <!-- 新建任务：底部「关联任务」区块右上角的按钮唤起它，建完自动关联到本文档。
       `{#key}` 保证换项目（换文档）时弹窗**重建**、重新拉下拉数据（它内部只在首次打开时加载）。 -->
  {#key docTaskProjectKey}
    <TaskCreateModal
      projectKey={docTaskProjectKey}
      open={showDocTaskCreate}
      allowChain={false}
      onClose={() => (showDocTaskCreate = false)}
      onCreated={(task) => void onDocTaskCreated(task)}
    />
  {/key}
</div>

<style>
  .editor-page { display: flex; flex-direction: column; min-height: calc(100vh - 96px); }

  /* 加载失败 / 无权限时的整页空占位。
     ⚠️ 不画框、不居中：它是**代替正文**的，所以要跟正文同一左边缘、在正文区里铺开
        （居中 + 虚线框会缩成页面中间一个小方块，很怪 —— 用户 2026-10-08 明确否掉）。
     ⚠️ 不给它高度会吊在页面顶端（`{:else if wiki}` 那支是靠 .editor-body 撑开的）。 */
  .load-fallback { flex: 1; display: flex; flex-direction: column; padding: 28px 0 80px; }

  /* 页面内顶栏（参考 wiky：面包屑 + 右侧操作） */
  .editor-topbar { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 4px 0 14px; }
  .crumbs { display: flex; align-items: center; gap: 8px; min-width: 0; font-size: 14px; }
  .crumb-link { border: none; background: none; padding: 0; color: var(--color-text-muted); cursor: pointer; font-size: 14px; }
  .crumb-link:hover { color: var(--color-text); }
  .crumb-sep { color: var(--color-text-muted); }
  .crumb-current { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .topbar-right { display: flex; align-items: center; gap: 10px; flex-shrink: 0; font-size: 12px; }
  .meta { color: var(--color-text-muted); }
  .save-hint { color: var(--color-text-muted); }
  .save-hint.dirty { color: var(--color-warning); font-weight: 500; }
  .save-hint.saved { color: var(--color-success); font-weight: 500; }

  /* 文档模板下拉的触发按钮：`ActionMenu` 写死 28×28 + 三点图标，这里收回顶栏的 24px 档，
     内容是「模板图标 + 下拉小箭头」，宽度自适应（所以 `width: auto`）。
     ⚠️ 必须写 `:global()`：`.am-trigger` / `.am-item` 长在子组件里，不加会被当死 CSS 整条剪掉。 */
  .topbar-right :global(.am-trigger) {
    width: auto; height: 24px; padding: 0 3px; gap: 1px;
    border-radius: var(--radius-md); color: var(--color-text-muted);
  }
  .topbar-right :global(.am-trigger svg) { width: 13px; height: 13px; }
  .topbar-right :global(.am-trigger:hover:not(:disabled)),
  .topbar-right :global(.am-trigger.open) { color: var(--color-text-secondary); background: var(--color-hover); }
  /* 触发按钮里那个小箭头：展开时转 180°。 */
  .tpl-caret { display: inline-flex; align-items: center; color: currentColor; transition: transform var(--transition-fast); }
  .tpl-caret.open { transform: rotate(180deg); }
  /* 菜单项里的图标：非危险项 muted（与 `WikiTreeNav` 的 `.menu-glyph` 同一套）。 */
  .menu-glyph { display: inline-flex; align-items: center; margin-right: 8px; color: var(--color-text-muted); }

  .conn { display: inline-flex; align-items: center; gap: 6px; color: var(--color-text-muted); }
  .conn-dot { width: 8px; height: 8px; border-radius: 50%; background: #888; }
  .conn-synced { color: #22c55e; } .conn-synced .conn-dot { background: #22c55e; box-shadow: 0 0 6px #22c55e80; }
  .conn-pending .conn-dot { background: #eab308; animation: pulse 1.2s infinite; }
  .conn-warn { color: #f97316; } .conn-warn .conn-dot { background: #f97316; }
  .conn-error { color: #ef4444; } .conn-error .conn-dot { background: #ef4444; }
  @keyframes pulse { 0%,100% { opacity: 1; } 50% { opacity: 0.4; } }

  /* 反向链接（正文下方）。刻意做得比正文轻 —— 它是补充信息，不该抢正文的注意力。 */
  .backlinks { margin-top: 8px; padding-top: 14px; border-top: 1px solid var(--color-border); }
  .backlinks h4 { margin: 0 0 8px; font-size: 12px; font-weight: 600; color: var(--color-text-muted); }
  .backlinks ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .backlinks a { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: var(--radius-sm); text-decoration: none; color: var(--color-text); font-size: 13px; }
  .backlinks a:hover { background: var(--color-hover); }
  .backlinks .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .backlinks small { flex: none; font-size: 11px; color: var(--color-text-muted); }

  /* 「插入文档链接」retired（docs/20）：文档引用已归入 @ 统一浮层。

  /* 「@人」内联自动补全浮层。position: fixed —— 坐标来自 EditorView.coordsAtPos（视口坐标系）。
     z-index 与 Dropdown 的 .dd-panel 对齐（1100），保证压得住正文。 */
  .mention-pop {
    position: fixed; z-index: 1100; width: 264px;
    display: flex; flex-direction: column; overflow: hidden;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-popover);
  }
  .mention-pop-head {
    display: flex; align-items: center; justify-content: space-between; gap: 8px;
    padding: 6px 10px; border-bottom: 1px solid var(--color-border-weak);
    font-size: 11.5px; color: var(--color-text-muted);
  }
  .mention-pop-head .kw { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-primary-strong); font-weight: 500; }
  .mention-pop-head .count { flex: none; }
  /* 浮层整体带 max-height 之后，列表必须能跟着缩（flex:1 1 auto + min-height:0），
     否则会把 head / foot 顶出可视区。216px 只是「空间充足时」的上限。 */
  .mention-pop-list { flex: 1 1 auto; min-height: 0; max-height: 216px; overflow-y: auto; padding: 4px; }
  .mention-pop-row {
    display: flex; align-items: center; gap: 8px; width: 100%;
    padding: 6px 8px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text);
    font: inherit; font-size: 13px; text-align: left; cursor: pointer;
  }
  .mention-pop-row.active { background: var(--color-primary-soft); }
  .mention-pop-row .glyph { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .mention-pop-row .glyph :global(svg) { width: 14px; height: 14px; }
  .mention-pop-row .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .mention-pop-row .ref-key { flex: none; max-width: 110px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-primary-strong); font-size: 12px; }
  .mention-pop-row .ref-group { flex: none; max-width: 72px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text-muted); font-size: 11px; border: 1px solid var(--color-border-weak); border-radius: 4px; padding: 0 4px; }
  .mention-pop-empty { padding: 12px 10px; text-align: center; font-size: 12.5px; color: var(--color-text-muted); }
  .mention-pop-foot {
    padding: 5px 10px; border-top: 1px solid var(--color-border-weak);
    font-size: 11px; color: var(--color-text-muted);
  }

  /* 「插入任务引用」独立浮层 retired（docs/20）：任务引用已归入 @ 统一浮层。

  /* 编辑主体：铺满 .content-scroll 容器(与其他页面容器一致) + 衬线大标题 */
  .editor-body { width: 100%; padding: 8px 0 80px; display: flex; flex-direction: column; gap: 12px; flex: 1; }
  .doc-title { font-family: Georgia, 'Songti SC', 'Noto Serif SC', serif; font-size: 38px; font-weight: 700; line-height: 1.25; border: none; background: transparent; color: var(--color-text); padding: 4px 2px; border-bottom: 1px solid transparent; outline: none; box-shadow: none; }
  .doc-title:focus, .doc-title:focus-visible { outline: none; box-shadow: none; border-bottom-color: var(--color-border); }
  .doc-title::placeholder { color: var(--color-text-muted); opacity: 0.5; }

  .editor-cell { min-height: 62vh; flex: 1; }
  /* 「从模板开始」提示。视觉刻意**轻**：它只是一条可选路径，不该比正文抢眼 ——
     无边框无底色，只有 hover 时浮出一层浅底。`align-self` 让它贴左，不被 flex 拉伸。 */
  .template-hint {
    display: inline-flex; align-items: center; gap: 6px;
    align-self: flex-start;
    padding: 4px 8px;
    border: 0; border-radius: var(--radius-md);
    background: transparent; color: var(--color-text-muted);
    font: inherit; font-size: 13px; cursor: pointer;
    transition: background-color var(--transition-fast), color var(--transition-fast);
  }
  .template-hint:hover { background: var(--color-hover); color: var(--color-text); }
  .template-hint strong { font-weight: 500; color: var(--color-primary); }

  /* 三个抽屉（版本历史 / 关联任务 / 文档权限）共用这一套外壳。
     原来三处各写一遍、类名却都叫 history-drawer —— 连「任务」「权限」抽屉也是，
     名字会误导人；2026-10-02 收口成 .drawer / .drawer-head。 */
  .drawer-backdrop { position: fixed; inset: 0; border: 0; padding: 0; background: var(--color-scrim); z-index: 90; cursor: default; }
  .drawer { position: fixed; top: 0; right: 0; bottom: 0; width: 340px; z-index: 91; background: var(--color-surface); border-left: 1px solid var(--color-border); box-shadow: -8px 0 24px rgba(0,0,0,0.12); padding: 16px; display: flex; flex-direction: column; gap: 12px; overflow-y: auto; }
  .drawer-head { display: flex; justify-content: space-between; align-items: center; }
  .drawer-head h3 { margin: 0; font-size: 15px; }
  /* 关闭按钮：与 lib/components/ModalSheet.svelte 那份**逐字一致**（无边框 28×28 + 裸 Icon）。
     不要再套 .top-btn —— 那会带出一圈 1px 边框，实测 29.9×31.5，与仓库自己的约定不符。 */
  .close-btn { display: inline-grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; background: transparent; color: var(--color-text-muted); border-radius: var(--radius-sm); cursor: pointer; transition: background-color var(--transition-fast), color var(--transition-fast); }
  .close-btn:hover { background: var(--color-hover); color: var(--color-text); }
  .bookmark-input { display: grid; gap: 6px; grid-template-columns: 1fr auto; }
  .bookmark-input input { padding: 6px 8px; border: 1px solid var(--color-border); border-radius: var(--radius-sm); background: var(--color-bg); color: var(--color-text); font-size: 13px; }
  /* ── 关联任务（反链接块，2026-10-08 从抽屉改为正文底部） ── */
  .task-links { margin-top: 8px; padding-top: 14px; border-top: 1px solid var(--color-border); }
  .task-links h4 { margin: 0 0 8px; font-size: 12px; font-weight: 600; color: var(--color-text-muted); }
  .task-links ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .task-links a { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: var(--radius-sm); text-decoration: none; color: var(--color-text); font-size: 13px; }
  .task-links a:hover { background: var(--color-hover); }
  .task-links .task-key { flex: none; font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }
  .task-links .task-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .task-links :global(.status-chip) { flex: none; }
  .task-links .task-link-item { display: flex; align-items: center; }
  .task-links .task-link-item a { flex: 1; min-width: 0; }
  .task-links .task-link-item.handoff a { background: color-mix(in srgb, var(--color-text-muted) 6%, transparent); }
  .task-links .task-link-item.handoff a:hover { background: color-mix(in srgb, var(--color-text-muted) 12%, transparent); }
  .handoff-tag {
    flex: none; font-size: 11px; padding: 1px 7px; border-radius: 999px;
    background: color-mix(in srgb, var(--color-primary) 10%, transparent);
    color: var(--color-primary); white-space: nowrap;
  }
  .task-unlink { flex: none; width: 24px; height: 24px; display: grid; place-items: center; border: none; background: transparent; color: var(--color-text-muted); border-radius: var(--radius-sm); cursor: pointer; }
  .task-unlink:hover { background: var(--color-hover); color: var(--color-danger); }
  .task-links-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 8px; }
  .task-links-head h4 { margin: 0; }
  /* 「新建任务」入口：虚线幽灵按钮，与任务详情页「关联文档」的 `.ghost-add` 同一视觉。
     ⚠️ 字段全交给弹窗（`TaskCreateModal`）—— 新建任务要填周期 / 状态 / 负责人等多个值，行内塞不下。 */
  .task-new-btn { flex: none; display: inline-flex; align-items: center; gap: 5px; min-height: 28px; padding: 4px 8px; font-size: 12px; color: var(--color-text-muted); background: transparent; border: 1px dashed var(--color-border); border-radius: var(--radius-sm); cursor: pointer; }
  .task-new-btn:hover:not(:disabled) { color: var(--color-primary-strong); border-color: var(--color-primary); background: var(--color-surface); }
  .task-new-btn:disabled { opacity: 0.55; cursor: not-allowed; }

  .version-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .version-list li { display: grid; gap: 4px; padding: 8px 10px; border-radius: var(--radius-sm); border: 1px solid var(--color-border); background: var(--color-bg); }
  .version-info { display: flex; gap: 6px; align-items: center; flex-wrap: wrap; font-size: 13px; }
  .version-num { font-weight: 600; }
  .commit-msg { color: var(--color-text-muted); font-size: 12px; flex: 1; }
  .kind-pill { font-size: 11px; padding: 1px 8px; border-radius: 10px; background: var(--color-hover); color: var(--color-text-secondary); }
  .kind-bookmark { background: #2563eb20; color: #3b82f6; }
  .kind-rollback { background: #dc262620; color: #ef4444; }
  .kind-auto_snapshot { background: #16a34a20; color: #22c55e; }
  .version-meta { display: flex; justify-content: space-between; align-items: center; }
  .version-meta .text-button { font-size: 12px; }
  .version-hint { margin: 0; color: var(--color-text-muted); font-size: 11px; line-height: 1.6; }
  .version-who { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  /* min-width:0 + 省略号：显示名可能很长，不能把右边的 +N −M 挤出抽屉 */
  .version-who small { color: var(--color-text-muted); font-size: 11px; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .change-badge { flex: none; font-family: var(--font-mono); font-size: 11px; color: var(--color-text-secondary); }
  .change-badge.no-change { font-family: inherit; color: var(--color-text-muted); }
  .empty-versions { padding: 12px; text-align: center; color: var(--color-text-muted); font-size: 13px; border: 1px dashed var(--color-border); border-radius: var(--radius-sm); }

  /* ── 变更对比弹窗 ────────────────────────────────────────────────────────
     抽屉只有 340px（内容 308px），逐行差异塞不下 ⇒ 单独走 900px 弹窗。 */
  .diff-toolbar { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  .diff-scope { display: inline-flex; border: 1px solid var(--color-border); border-radius: var(--radius-sm); overflow: hidden; }
  .scope-btn { padding: 5px 12px; border: 0; background: transparent; color: var(--color-text-secondary); font-size: 12px; cursor: pointer; }
  .scope-btn + .scope-btn { border-left: 1px solid var(--color-border); }
  .scope-btn:hover:not(:disabled) { background: var(--color-hover); color: var(--color-text); }
  .scope-btn.active { background: var(--color-primary-soft); color: var(--color-primary-strong); font-weight: 500; }
  .scope-btn:disabled { opacity: 0.45; cursor: not-allowed; }
  .diff-stat { display: inline-flex; gap: 10px; font-family: var(--font-mono); font-size: 12px; }
  .stat-none { color: var(--color-text-muted); font-family: inherit; }
  /* ⚠️ 语义色**不能直接当文字色**：浅色主题实测绿字 #2fa36b 压在自己 10% 底色上只有 2.25:1、
     红字 2.75:1，远低于 4.5 的可读线（深色主题没事 —— 只截深色图是发现不了的）。
     混一档当前主题的正文色：浅色主题混出深绿/深红、深色主题混出浅绿/浅红，两套都够，
     而且不写死 hex（语义色在明暗两套里值不同）。 */
  .stat-add { color: color-mix(in srgb, var(--color-success) 55%, var(--color-text)); }
  .stat-del { color: color-mix(in srgb, var(--color-danger) 55%, var(--color-text)); }
  .diff-sub { margin: 0; color: var(--color-text-muted); font-size: 12px; }
  .diff-note { margin: 0; padding: 8px 10px; border-radius: var(--radius-sm); background: color-mix(in srgb, var(--color-warning) 12%, transparent); color: var(--color-text-secondary); font-size: 12px; line-height: 1.6; }
  /* 差异自己滚，工具栏和副标题留在上面（modal-body 本身也会滚，但那是最后手段） */
  .diff-box { border: 1px solid var(--color-border); border-radius: var(--radius-sm); background: var(--color-bg); max-height: 56vh; overflow: auto; padding: 6px 0; }
  .diff-empty { margin: 0; padding: 20px; text-align: center; color: var(--color-text-muted); font-size: 13px; }
  .diff-line { display: grid; grid-template-columns: 20px 1fr; align-items: start; color: var(--color-text); font-family: var(--font-mono); font-size: 12px; line-height: 1.6; }
  /* 有逐行作者时多一列（谁 + 什么时候）。没有那份数据时**整列不渲染**，正文就能多占 116px。 */
  .diff-box.with-author .diff-line { grid-template-columns: 116px 20px 1fr; }
  .diff-author {
    display: flex; align-items: baseline; gap: 5px; padding-right: 8px;
    overflow: hidden; white-space: nowrap; user-select: none;
    font-family: var(--font-ui); font-size: 11px; color: var(--color-text-secondary);
  }
  .diff-author-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  /* ⚠️ 日期**不能**用 --color-text-muted：10px 的小字在浅色主题的增/删行底色上只有 3.33:1
     （实测），低于 4.5:1。--color-text-secondary 实测 5.69:1（浅）/ 10.87:1（深）。
     名字与日期的层次只靠字号（11px vs 10px）区分，不靠颜色 —— 颜色这一档不够分。 */
  .diff-author-date { flex: none; font-size: 10px; }
  /* 未标注也用 text-secondary（muted 在浅色增删行上只有 4.12:1），靠斜体跟真人名字区分。 */
  .diff-author.unattributed { font-style: italic; }
  .diff-sign { text-align: center; user-select: none; }
  /* ⚠️ min-height 是给**空行**用的，**删不得**：真实组件里空行是 0px（实测），
     整行会塌成一条线。别拿隔离复刻页来验这一条 —— 复刻页里 `<span></span>`
     **没有空的文本节点**，Chrome 照样给行盒、量到 19.2px，会得出「不需要 min-height」的假结论。 */
  .diff-text { display: block; min-height: 1.6em; white-space: pre-wrap; word-break: break-word; }
  /* 增删的信号走「整行底色 + 符号」，**不走正文颜色** —— 12px 小字的颜色是最不可靠的通道，
     整行底色的色相是大面积感知，两套主题下都稳。 */
  .diff-line.diff-add { background: color-mix(in srgb, var(--color-success) 16%, transparent); }
  .diff-line.diff-del { background: color-mix(in srgb, var(--color-danger) 16%, transparent); }
  .diff-line.diff-add .diff-sign { color: color-mix(in srgb, var(--color-success) 55%, var(--color-text)); }
  .diff-line.diff-del .diff-sign { color: color-mix(in srgb, var(--color-danger) 55%, var(--color-text)); }
  .diff-line.diff-same { color: var(--color-text-secondary); }
  /* 用 text-secondary 而不是 muted：11px 的小字在浅色主题的 --color-hover 底上只有 4.4:1 */
  .diff-skip { padding: 3px 10px; color: var(--color-text-secondary); font-size: 11px; background: var(--color-hover); text-align: center; }

  /* ── 文档权限抽屉 ───────────────────────────────────────────────────────
     授权条目**不再**复用版本历史的 .version-list / .version-info / .kind-pill /
     .version-meta —— 那套是「版本时间线」的语义，借过来会让授权行长得像版本记录。
     .version-* 那组留在下面给**版本历史抽屉**用（那边才是真的时间线）。 */
  .grant-section { display: grid; gap: 10px; }
  .grant-section + .grant-section { padding-top: 14px; border-top: 1px solid var(--color-border-weak); }
  .grant-section h4 { margin: 0; font-size: 13px; font-weight: 600; }
  .grants-hint { margin: 0; color: var(--color-text-muted); font-size: 12px; }
  .scope-pill { font-size: 11px; padding: 1px 8px; border-radius: 10px; flex: none; }
  .scope-pill.dept { background: rgba(34,197,94,0.12); color: #16a34a; }
  .scope-pill.public { background: rgba(234,179,8,0.12); color: #ca8a04; }
  /* 「添加授权」表单与「已授权」列表的样式**搬去了 `$lib/features/wiki/GrantEditor.svelte`**。
     不搬不行：目录授权要用同一套控件，而 Svelte 的样式有作用域 —— 组件内部渲染的元素
     吃不到这个页面里的 `.grant-*` 规则。这里只留「可见范围」那一段用得到的几条。 */
  @media (max-width: 860px) {
    .meta { display: none; }
  }
</style>
