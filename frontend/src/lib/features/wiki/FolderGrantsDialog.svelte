<script lang="ts">
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import GrantEditor from './GrantEditor.svelte';
  import { listFolderGrants, addFolderGrant, revokeFolderGrant, type WikiFolderGrantView, type WikiFolderView } from '$lib/api/wikis';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import type { GrantInput, GrantRow } from './grants';

  /**
   * 目录权限：管理一个**已有目录**的授权。
   *
   * 与「新建目录」弹窗是同一套控件（`GrantEditor`），区别只在于这里的授权是**真的落库**的
   * —— 那个弹窗里是本地攒着、建完目录才提交。
   *
   * ⚠️ 这些授权**只管目录里的文档**，不赋予改目录本身（改名 / 删除）的权力
   *    （后端 `folders::ensure_perm` 刻意不读 `wiki_folder_grants`）。
   * ⚠️ 2026-10-08 起**不再自己拉部门列表**：授权对象由 `GrantTargetPicker` 从
   *    `/departments/org-tree` 取（那份是全公司的，`listDepartments()` 对非超管只有
   *    自己那棵子树）。
   */
  let {
    open = false,
    folder = null,
    onClose,
  }: {
    open?: boolean;
    folder?: WikiFolderView | null;
    onClose: () => void;
  } = $props();

  let grants = $state<WikiFolderGrantView[]>([]);
  let submitting = $state(false);
  // 普通变量(非 $state):在 $effect 里读它不会变成依赖
  let loadedFor: string | null = null;

  // 每次「打开 + 换目录」重新拉一次。⚠️ 依赖是 `open` / `folder.id`,
  //    里面**不能**读 `grants.length` 之类 —— 否则拉回来就把自己再触发一遍。
  $effect(() => {
    const id = open ? (folder?.id ?? null) : null;
    if (!id) {
      loadedFor = null;
      return;
    }
    if (loadedFor === id) return;
    loadedFor = id;
    void reload(id);
  });

  async function reload(id: string) {
    try {
      grants = (await listFolderGrants(id)).data;
    } catch (e) {
      toastErr(e, '加载目录授权失败');
    }
  }

  async function onAdd(input: GrantInput): Promise<boolean> {
    if (!folder || submitting) return false;
    submitting = true;
    try {
      const res = await addFolderGrant(folder.id, input);
      // upsert 语义:同一受权对象覆盖旧条目
      grants = [...grants.filter((g) => !(g.grantee_type === res.data.grantee_type && g.grantee_id === res.data.grantee_id)), res.data];
      toast.success('已授权');
      return true;
    } catch (e) {
      toastErr(e, '授权失败');
      return false;
    } finally {
      submitting = false;
    }
  }

  async function onRevoke(g: GrantRow) {
    if (!folder) return;
    try {
      await revokeFolderGrant(folder.id, g.id);
      grants = grants.filter((x) => x.id !== g.id);
      toast.success('已收回');
    } catch (e) {
      toastErr(e, '收回失败');
    }
  }
</script>

<ModalSheet {open} title={folder ? `目录权限 · ${folder.name}` : '目录权限'} {onClose}>
  {#snippet body()}
    <p class="hint">这里的授权作用于目录里的文档（目录下所有文档都继承）。它不影响谁能改这个目录本身。</p>
    <GrantEditor
      {grants}
      {submitting}
      layout="inline"
      emptyHint="还没有授权。目录里的文档按各自的规则可见。"
      onAdd={onAdd}
      onRevoke={onRevoke}
    />
  {/snippet}

  {#snippet foot()}
    <button class="btn btn-secondary" type="button" onclick={onClose}>关闭</button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳(scrim / 卡片 / 标题栏 / 底栏)已收口到 ModalSheet.svelte */
  .hint { margin: 0; color: var(--color-text-muted); font-size: 12px; line-height: 1.6; }
</style>
