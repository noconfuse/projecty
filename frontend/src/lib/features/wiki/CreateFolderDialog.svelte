<script lang="ts">
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import GrantEditor from './GrantEditor.svelte';
  import { addFolderGrant, type WikiScope } from '$lib/api/wikis';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { wikiTree } from './wiki-tree.svelte';
  import type { GrantInput, GrantRow } from './grants';

  /**
   * 新建目录：**目录名 + 授权一起填**。
   *
   * 为什么授权要在这里填、而不是建完再进目录权限里加：用户要的就是「建目录时顺手把
   * 这个目录给谁用定了」——建完再回头找一遍入口是两趟事。
   *
   * ⚠️ 授权接口要**目录 id**，所以顺序只能是「先建目录，再逐条授权」。
   *    因此下面这份 `pending` 是**纯本地状态**：`GrantEditor` 只管往它里面加/减，
   *    点「创建」时才真正发请求。
   * ⚠️ 某一条授权失败**不回滚目录** —— 目录名是用户填的、有价值的，而且目录权限弹窗里
   *    可以重试。只在 toast 里说清楚哪几条失败了。
   * ⚠️ 2026-10-08 起**不再自己拉部门列表**：授权对象由 `GrantTargetPicker` 从
   *    `/departments/org-tree` 取；待提交记录的显示名直接用选择器给的 `label`。
   */
  let {
    open = false,
    scope,
    scope_id = null,
    onClose,
  }: {
    open?: boolean;
    scope: WikiScope;
    scope_id?: string | null;
    onClose: () => void;
  } = $props();

  let name = $state('');
  let pending = $state<GrantRow[]>([]);
  let submitting = $state(false);
  let seq = 0;

  // 每次打开重置。⚠️ 依赖只有 `open` —— 里面**不能**读 `pending.length` 这类会变的东西,
  //    否则一加授权就把用户填的目录名清空了。
  $effect(() => {
    if (!open) return;
    name = '';
    pending = [];
  });

  /** 先攒在本地。`grantee_id` 这里存的是「账号字符串 / 部门 id」,提交时再区分。 */
  async function addPending(input: GrantInput, label: string): Promise<boolean> {
    seq += 1;
    pending = [
      ...pending,
      {
        id: `pending-${seq}`,
        grantee_type: input.grantee_type,
        grantee_id: input.grantee_type === 'user' ? (input.account ?? '') : (input.department_id ?? ''),
        grantee_name: label,
        perm: input.perm,
        created_at: new Date().toISOString(),
      },
    ];
    return true;
  }

  function removePending(g: GrantRow) {
    pending = pending.filter((x) => x.id !== g.id);
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed || submitting) return;
    submitting = true;
    try {
      // 走 store 而不是裸 API:store 的 createFolder 会顺带刷新整棵树(目录/文档分组)
      const created = await wikiTree.createFolder({ name: trimmed, scope, scope_id: scope_id ?? undefined });
      const failed: string[] = [];
      for (const g of pending) {
        try {
          await addFolderGrant(created.id, {
            grantee_type: g.grantee_type,
            account: g.grantee_type === 'user' ? g.grantee_id : undefined,
            department_id: g.grantee_type === 'department' ? g.grantee_id : undefined,
            perm: g.perm,
          });
        } catch (e) {
          failed.push(`${g.grantee_name}（${e instanceof Error ? e.message : '授权失败'}）`);
        }
      }
      if (failed.length) {
        toastErr(new Error(failed.join('；')), `目录已创建，但有 ${failed.length} 项授权失败`);
      } else {
        toast.success(pending.length ? `目录已创建，并授权 ${pending.length} 项` : '目录已创建');
      }
      onClose();
    } catch (e) {
      toastErr(e, '创建目录失败');
    } finally {
      submitting = false;
    }
  }
</script>

<ModalSheet {open} title="新建目录" {onClose} onSubmit={submit}>
  {#snippet body()}
    <div class="form-grid">
      <label>
        <span>目录名</span>
        <input class="field" bind:value={name} placeholder="如：设计文档 / 会议纪要" />
      </label>
    </div>
    <GrantEditor
      grants={pending}
      layout="inline"
      emptyHint="还没有授权。目录建好后，里面的文档都会继承这里的授权。"
      onAdd={addPending}
      onRevoke={removePending}
    />
  {/snippet}

  {#snippet foot()}
    <button class="btn btn-secondary" type="button" onclick={onClose}>取消</button>
    <button class="btn btn-primary" type="submit" disabled={submitting || !name.trim()}>
      {submitting ? '创建中…' : '创建'}
    </button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳(scrim / 卡片 / 标题栏 / 底栏)已收口到 ModalSheet.svelte */
</style>
