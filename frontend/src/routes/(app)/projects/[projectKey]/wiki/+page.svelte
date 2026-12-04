<script lang="ts">
  import { page } from '$app/state';
  import { createWiki, deleteWiki, listWikis, type WikiView } from '$lib/api/wikis';
  import DocPreviewModal from '$lib/features/wiki/DocPreviewModal.svelte';
  import { getProject, listProjectMembers } from '$lib/api/projects';
  import { wikiTree } from '$lib/features/wiki/wiki-tree.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { canWriteTask } from '$lib/features/task-permissions';
  import type { ProjectMember } from '$lib/api/types';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { onMount } from 'svelte';

  const projectKey = $derived(decodeURIComponent(page.params.projectKey ?? ''));

  let wikis = $state<WikiView[]>([]);
  let members = $state<ProjectMember[]>([]);
  let loading = $state(true);

  // 权限:项目文档的**写** = Member+。
  // 后端 `wiki/service.rs::check_permission` 的 project 分支,写操作取 `can_create_task()`
  // (与任务写同口径);`create` 的 project 分支也已补同一判据 ⇒ 这里镜像它。
  // 复用唯一出口 `lib/features/task-permissions.ts`,别内联写回去。
  // ⚠️ 本页此前**三处写入口全无门禁** ⇒ 只能看项目的人也会看到「＋新建文档 / 行内删除」,点一次 403 一次。
  const canWrite = $derived(canWriteTask(meStore.current, members));
  let showModal = $state(false);
  let newTitle = $state('');
  let creating = $state(false);
  // 点行 = 只读预览（DocPreviewModal，与任务详情同一套）；要编辑在弹层底栏「在知识库打开」。
  let previewDoc = $state<{ id: string; title: string } | null>(null);

  // 按 project_key 取项目 id。
  // ⚠️ 这里以前是 `listProjects()` + `items.find(p => p.project_key === projectKey)` ——
  //   而 `listProjects()` 的 `pageSize` **默认 12**、排序是 `updated_at DESC`，
  //   于是实际只在「当前用户可见的、最近更新的**前 12 个**项目」里找这个 key：
  //   打开一个久未更新的项目（本地库实测第 13 个是 `ALT`「Agent全链路测试」）时
  //   `find` 落空 ⇒ 抛「项目不存在」，**整页不可用，而项目明明在库里**。
  //   按 key 取单个资源就走按 key 的接口：`GET /projects/{project_key}`。
  //   项目首页（`projects/[projectKey]/+page.svelte`）和项目设置页都是这么写的，
  //   全仓只有这个 wiki 页把「分页列表」当成了「按 key 查找」。
  async function resolveProjectId(): Promise<string> {
    return (await getProject(projectKey)).data.id;
  }

  async function load() {
    loading = true;
    try {
      const res = await listWikis('project', await resolveProjectId());
      wikis = res.data;
    } catch (e) {
      toastErr(e, '加载失败');
    } finally {
      // ⚠️ 顺序有意为之:成员列表是 `canWrite` 的依赖,必须在 `loading` 落下前就绪,
      //    否则「＋新建文档 / 行内删除」首帧会闪一下。取不到就保持空(宁可少显示入口)。
      try { members = (await listProjectMembers(projectKey)).data.items; } catch { /* 忽略 */ }
      loading = false;
    }
  }
  onMount(load);

  async function onCreate() {
    if (!canWrite) return;
    if (!newTitle.trim()) return;
    creating = true;
    try {
      const res = await createWiki({
        scope: 'project',
        scope_id: await resolveProjectId(),
        title: newTitle.trim(),
        // 不传 source:正文留空(Notion 式),标题只存在于标题框。
        // 与 WikiTreeActions.onCreateDoc 同一判据 —— 以前这里也塞了
        // `# ${title}\n\n开始编辑...`,导致正文第一行重复标题,且改标题不会同步正文。
        // 导出的 .md 由后端 export_markdown 补标题行。
      });
      showModal = false;
      newTitle = '';
      toast.success('文档已创建');
      wikis = [res.data, ...wikis];
      // 同步知识库侧栏:桶已加载过则就地插入(新文档立即出现在树里,且跳到它自带高亮);
      // 桶还没加载过(项目未展开过)则静默跳过 —— 进编辑器后侧栏 revealDoc 会首拉,能拿到它。
      wikiTree.addDoc(res.data);
    } catch (e) {
      toastErr(e, '创建失败');
    } finally {
      creating = false;
    }
  }

  async function onDelete(wiki: WikiView) {
    if (!canWrite) return;
    if (!(await confirmDialog({
      title: '删除文档',
      message: `确定删除「${wiki.title}」吗？此操作不可撤销。`,
      confirmLabel: '删除',
      danger: true,
    }))) return;
    try {
      await deleteWiki(wiki.id);
      wikis = wikis.filter(w => w.id !== wiki.id);
      wikiTree.removeDoc(wiki.id); // 同步知识库侧栏,已展开的树里那一条跟着消失
      toast.success('已删除');
    } catch (e) {
      toastErr(e, '删除失败');
    }
  }

</script>

<div class="wiki-page">
  <!-- 页头与任务页同款紧凑结构:左 meta 右操作,一级 tab 已承担页面标识,不再重复标题。 -->
  <header class="page-head">
    <div class="meta-row">
      {#if !loading}
        <span class="meta-item">共 {wikis.length} 篇</span>
      {/if}
    </div>
    <div class="header-actions">
      {#if canWrite}
        <button class="btn btn-primary btn-sm" type="button" onclick={() => (showModal = true)}>＋ 新建文档</button>
      {/if}
    </div>
  </header>

  {#if loading}
    <LoadingState label="加载文档列表…" />
  {:else if wikis.length === 0}
    <EmptyState title="还没有文档" actionLabel={canWrite ? '新建第一个文档' : undefined} onAction={() => (showModal = true)} />
  {:else}
    <!-- Notion 风格行式列表:无边框卡片,细分隔线 + hover 整行浅灰,操作按钮 hover 淡入。
         点行默认开只读预览(不再直跳编辑器),键盘 Enter/Space 同效。 -->
    <div class="doc-list">
      {#each wikis as wiki}
        <div
          class="doc-row"
          role="button"
          tabindex="0"
          onclick={() => (previewDoc = { id: wiki.id, title: wiki.title })}
          onkeydown={(e) => { if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); previewDoc = { id: wiki.id, title: wiki.title }; } }}
        >
          <span class="doc-icon"><Icon name="doc" size={15} /></span>
          <span class="doc-title">{wiki.title}</span>
          <span class="doc-meta">v{wiki.version} · {new Date(wiki.last_modified_at).toLocaleString()}</span>
          {#if canWrite}
            <button
              class="btn btn-danger btn-sm icon-btn doc-delete"
              type="button"
              title="删除文档"
              onclick={(e) => { e.stopPropagation(); onDelete(wiki); }}
            >
              <Icon name="trash" size={13} />
            </button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  <Modal open={showModal} title="新建文档" onClose={() => (showModal = false)}>
    <form id="project-wiki-create-form" class="form-stack" onsubmit={(event) => { event.preventDefault(); onCreate(); }}>
      <label><span>标题</span>
        <!-- 弹窗打开即聚焦标题是有意的 UX,豁免 autofocus 检查 -->
        <!-- svelte-ignore a11y_autofocus -->
        <input class="field" bind:value={newTitle} placeholder="如：迭代计划 / 接口规范" autofocus />
      </label>
    </form>
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (showModal = false)}>取消</button>
      <button class="btn btn-primary" type="submit" form="project-wiki-create-form" disabled={creating || !newTitle.trim()}>
        {creating ? '创建中…' : '创建'}
      </button>
    {/snippet}
  </Modal>

  <DocPreviewModal doc={previewDoc} projectKey={projectKey} onClose={() => (previewDoc = null)} />
</div>

<style>
  /* 页头间距由 .page-head margin-bottom 提供,与任务页一致,不再叠加 grid gap */
  .wiki-page { display: grid; }
  /* .page-head / .meta-row / .header-actions 已统一在 components.css */
  .doc-list { display: grid; }
  .doc-row { display: flex; align-items: center; gap: 10px; padding: 5px 8px; border-bottom: 1px solid var(--color-border-weak); border-radius: var(--radius-md); cursor: pointer; transition: background var(--transition-fast); }
  .doc-row:hover { background: var(--color-hover); }
  .doc-icon { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .doc-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; font-weight: 500; }
  .doc-meta { flex: none; margin-left: auto; color: var(--color-text-muted); font-size: 12px; }
  .doc-delete { flex: none; opacity: 0; transition: opacity var(--transition-fast), background-color var(--transition-fast), color var(--transition-fast); }
  .doc-row:hover .doc-delete, .doc-delete:focus-visible { opacity: 1; }
  /* 弹窗外壳(遮罩 / 卡片 / 标题 / 按钮行)已收口到 Modal.svelte —— 原来这里有一份手写的
     .modal-backdrop + .modal,且把输入框底色本地覆盖成了 --color-bg(全站标准是 --color-surface-sunken),
     同一个产品里两个「新建文档」弹窗长得不一样。2026-09-30 一并清掉。 */
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
</style>
