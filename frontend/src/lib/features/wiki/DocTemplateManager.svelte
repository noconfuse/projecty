<script lang="ts">
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import {
    listDocTemplates,
    updateDocTemplate,
    deleteDocTemplate,
    type DocTemplateView,
  } from '$lib/api/doc-templates';

  /**
   * 文档模板**管理**弹窗（docs/20 §7）：只做「改名 / 删除」。
   *
   * ⚠️ 为什么单独一个弹窗、而不是塞进 `DocTemplatePicker`（2026-10-09 用户要求）：
   *   选择弹窗里混进写操作后，用户原话「选择模板就选择模板，搞那么多乱七八糟的干什么」。
   *   ⇒ 选择 / 另存为 / 管理 三件事各归各位：
   *     - 选 → `DocTemplatePicker.svelte`；
   *     - 存 → 编辑器顶栏那个模板下拉里的「另存为模板」（`wiki/[wikiId]/+page.svelte`）；
   *     - 管 → 本组件。
   *
   * ⚠️ 能不能改**不由前端推**，直接用服务端下发的 `can_edit`
   *   （超管可改一切；内置模板对其余人是只读；其余只有创建者能改）。
   *
   * ⚠️ 模板是**全局共享**的（表里没有 project_id / department_id），
   *   所以这里列出的是**全公司**的模板，不按项目 / 部门过滤。
   */
  let { open = false, onClose }: { open?: boolean; onClose: () => void } = $props();

  let templates = $state<DocTemplateView[]>([]);
  let loading = $state(false);
  let failed = $state(false);
  /** 正在写（改名 / 删除）。防连点，也让按钮有个 disabled 态。 */
  let busy = $state(false);

  async function load() {
    loading = true;
    failed = false;
    try {
      templates = (await listDocTemplates()).data;
    } catch (e) {
      failed = true;
      console.error('[docTemplates] 模板列表加载失败', e);
    } finally {
      loading = false;
    }
  }

  // 每次打开都重新拉一次：模板是全局共享的，别人随时可能加了一个。
  // ⚠️ 依赖只有 `open`；`load()` 里全是「写」没有「读」，不会自己触发自己。
  $effect(() => {
    if (!open) return;
    void load();
  });

  async function renameTemplate(tpl: DocTemplateView) {
    if (busy) return;
    const name = await promptDialog({
      title: '重命名模板',
      label: '模板名',
      initial: tpl.title,
      confirmLabel: '保存',
    });
    const title = name?.trim();
    if (!title || title === tpl.title) return;
    busy = true;
    try {
      await updateDocTemplate(tpl.id, { title });
      toast.success('模板已重命名');
      await load();
    } catch (e) {
      // 同名时后端回 409「同名模板已存在」，`toastErr` 会把它显示出来
      toastErr(e, '重命名失败');
    } finally {
      busy = false;
    }
  }

  async function removeTemplate(tpl: DocTemplateView) {
    if (busy) return;
    const ok = await confirmDialog({
      title: '删除模板',
      message: `确定删除模板「${tpl.title}」吗？已经用它建好的文档不受影响。`,
      confirmLabel: '删除',
      danger: true,
    });
    if (!ok) return;
    busy = true;
    try {
      await deleteDocTemplate(tpl.id);
      toast.success('模板已删除');
      await load();
    } catch (e) {
      toastErr(e, '删除失败');
    } finally {
      busy = false;
    }
  }
</script>

<ModalSheet {open} title="管理模板" width={560} {onClose}>
  {#snippet body()}
    <p class="lead">模板是全公司共享的。要新建模板，在编辑器顶栏的模板菜单里选「另存为模板」。</p>

    {#if loading}
      <p class="state-hint">加载中…</p>
    {:else if failed}
      <p class="state-hint">加载失败，请稍后重试。</p>
    {:else if templates.length === 0}
      <p class="state-hint">还没有模板。</p>
    {:else}
      <ul class="tpl-list">
        {#each templates as tpl (tpl.id)}
          <li class="tpl-row">
            <div class="tpl-info">
              <div class="tpl-title-line">
                <span class="tpl-title" title={tpl.title}>{tpl.title}</span>
                {#if tpl.is_builtin}<span class="badge">内置</span>{/if}
              </div>
              {#if tpl.description}
                <p class="tpl-desc" title={tpl.description}>{tpl.description}</p>
              {/if}
              <p class="tpl-meta">
                {#if tpl.is_builtin}
                  <!-- ⚠️ 别写「不可修改」：超管的 `can_edit` 对内置也是 true，那一行旁边
                       就摆着改名 / 删除按钮，文案会自相矛盾。有没有按钮本身就是答案。 -->
                  随产品提供
                {:else}
                  由 {tpl.created_by_name || '未知用户'} 创建
                {/if}
              </p>
            </div>
            <div class="tpl-actions">
              {#if tpl.can_edit}
                <!-- 只有 `can_edit` 的模板才给改名 / 删除。内置模板对非超管是只读的，
                     后端也会再判一次 —— 这里只是不让用户白点。 -->
                <button
                  class="btn-sm icon-btn btn-muted"
                  type="button"
                  disabled={busy}
                  onclick={() => renameTemplate(tpl)}
                  title="重命名模板"
                  aria-label="重命名模板"
                ><Icon name="pencil" size={14} /></button>
                <button
                  class="btn-sm icon-btn btn-danger"
                  type="button"
                  disabled={busy}
                  onclick={() => removeTemplate(tpl)}
                  title="删除模板"
                  aria-label="删除模板"
                ><Icon name="trash" size={14} /></button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  {/snippet}

  {#snippet foot()}
    <button class="btn btn-secondary" type="button" onclick={onClose}>关闭</button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳（scrim / 卡片 / 标题栏 / 底栏）已收口到 ModalSheet.svelte */

  .lead { margin: 0 0 10px; color: var(--color-text-muted); font-size: 12px; }
  .state-hint { margin: 0; padding: 8px 0; color: var(--color-text-muted); font-size: 13px; }

  .tpl-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .tpl-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px;
    border-bottom: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    transition: background-color var(--transition-fast);
  }
  .tpl-row:hover { background: var(--color-hover); }
  .tpl-info { flex: 1; min-width: 0; }
  .tpl-title-line { display: flex; align-items: center; gap: 6px; }
  .tpl-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 500;
  }
  /* 「内置」角标。⚠️ 不用主色：它不是状态，只是个来源说明，抢眼会让人以为要优先选它。 */
  .badge {
    flex: none;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--color-hover);
    color: var(--color-text-muted);
    font-size: 11px;
  }
  .tpl-desc {
    margin: 2px 0 0;
    overflow: hidden;
    color: var(--color-text-secondary);
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tpl-meta { margin: 2px 0 0; color: var(--color-text-muted); font-size: 11px; }
  .tpl-actions { flex: none; display: flex; align-items: center; gap: 6px; }
</style>
