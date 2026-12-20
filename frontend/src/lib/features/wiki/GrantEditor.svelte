<script lang="ts">
  import { formatDate, formatDateTime } from '$lib/format';
  import GrantTargetPicker from './GrantTargetPicker.svelte';
  import type { GrantInput, GrantRow, GrantTarget } from './grants';

  /**
   * 授权编辑器:「添加授权」表单 + 「已授权」列表。**三处共用** ——
   * 文档权限抽屉、新建目录弹窗、目录权限抽屉。
   *
   * 收口前这套控件只长在文档抽屉里;目录授权要用同一套,不抽出来就得抄三遍
   * (而三份的表单校验与文案迟早漂移)。
   *
   * ⚠️ 组件**只管界面与本地表单状态**:请求、toast、错误处理全由调用方通过 `onAdd` /
   *    `onRevoke` 注入 —— 文档授权与目录授权是两个不同的接口,共用 UI 就够了。
   * ⚠️ 样式是**组件自带**的(Svelte 默认作用域),别指望父页面的 `.grant-*` 能生效。
   *    文档页里还留着 `.grant-section` / `.grants-hint` 那几条给「默认可见范围」用。
   * ⚠️ 「给谁」的数据来自 `GrantTargetPicker` 自己（`GET /departments/org-tree`），
   *    组件**不再接收 `depts` prop** —— 三个调用处原来各拉一遍部门列表，现在都不用了。
   */
  let {
    grants,
    submitting = false,
    emptyHint,
    addTitle = '添加授权',
    layout = 'stacked',
    onAdd,
    onRevoke
  }: {
    grants: GrantRow[];
    submitting?: boolean;
    /** 一条授权都没有时显示的文案(文档与目录的措辞不同,由调用方给)。 */
    emptyHint: string;
    /**
     * 「加授权」这一段的标题。默认「添加授权」给两个目录弹窗用;
     * **文档抽屉传「额外授权」** —— 它上面还有一段「默认可见范围」,「额外」两字是相对那段说的。
     */
    addTitle?: string;
    /**
     * 表单版式,按**容器宽度**选:
     * - `stacked`(默认,给 308px 的文档抽屉):标签在左、两行堆叠、按钮右对齐;
     * - `inline`(给 442px 的目录弹窗):标签在上、两组并排、按钮贴最右。
     *
     * ⚠️ 为什么用 prop 而不是 `@container`:容器查询要给祖先加 `container-type`,
     *    而它隐含 `contain: layout` ⇒ 那个祖先会成为 **`position: fixed` 后代的包含块**。
     *    `GrantTargetPicker` 的面板正是 fixed 定位、按 `getBoundingClientRect()` 的**视口**
     *    坐标算 left/top ⇒ 一旦祖先变成包含块,面板会整体偏移。2026-10-08 权衡后走显式 prop。
     */
    layout?: 'stacked' | 'inline';
    /**
     * 返回 `true` 表示授权成功 —— 只有成功才清空已选对象。
     * `label` 是所选对象的**显示名**（人 = 姓名、部门 = 部门名），仅供调用方做本地展示
     * （新建目录弹窗里那条待提交记录）。⚠️ **别把它拼进请求体** —— 后端只认
     * `account` / `department_id`。
     */
    onAdd: (input: GrantInput, label: string) => Promise<boolean>;
    onRevoke: (grant: GrantRow) => void;
  } = $props();

  /** 组织架构树里选中的对象。 */
  let picked = $state<GrantTarget | null>(null);
  /**
   * 「直接输入账号」兜底。存在的理由：`/departments/org-tree` 现在虽然对所有人开放，
   * 但**账号本身**仍然只能手输 —— 有些人的账号不在任何部门里（外部协作、临时账号），
   * 砍掉这个入口会让原来能授权的对象变成授不了。
   */
  let manual = $state(false);
  let manualAccount = $state('');
  let grantPerm = $state<'read' | 'write'>('read');

  // 文档自己的授权 vs 从所在目录继承来的 —— 分两组显示。继承来的不能在这里收回。
  const ownGrants = $derived(grants.filter((g) => g.source !== 'folder'));
  const inheritedGrants = $derived(grants.filter((g) => g.source === 'folder'));

  /** 最终要提交的对象：手输模式看输入框，否则看树选择器。 */
  const target = $derived<GrantTarget | null>(
    manual
      ? manualAccount.trim()
        ? { type: 'user', account: manualAccount.trim(), label: manualAccount.trim() }
        : null
      : picked
  );

  async function submit() {
    if (submitting || !target) return;
    const input: GrantInput =
      target.type === 'user'
        ? { grantee_type: 'user', account: target.account, perm: grantPerm }
        : { grantee_type: 'department', department_id: target.department_id, perm: grantPerm };
    const ok = await onAdd(input, target.label);
    if (ok) {
      picked = null;
      manualAccount = '';
    }
  }

  function useManual(next: boolean) {
    manual = next;
    // 两种模式各自留着自己的选择，但切过去时把另一边的残留清掉，
    // 免得「看着是手输、其实提交的还是树里选的那个人」。
    if (next) picked = null;
    else manualAccount = '';
  }
</script>

<section class="grant-section">
  <h4>{addTitle}</h4>
  <div class="grant-form" class:inline={layout === 'inline'}>
    <div class="grant-field">
      <span class="grant-label">给谁</span>
      <div class="grant-who">
        {#if manual}
          <input class="field" class:small={layout === 'stacked'} bind:value={manualAccount} placeholder="登录账号 account" />
        {:else}
          <GrantTargetPicker value={picked} onselect={(t) => (picked = t)} />
        {/if}
      </div>
    </div>
    <div class="grant-field">
      <span class="grant-label">权限</span>
      <div class="grant-actions">
        <!-- 权限只有两档,用分段控件代替下拉:少一次点击、当前档位直接可见 -->
        <div class="segmented" role="group" aria-label="授权权限">
          <button
            type="button"
            class:active={grantPerm === 'read'}
            aria-pressed={grantPerm === 'read'}
            onclick={() => (grantPerm = 'read')}
          >
            可读
          </button>
          <button
            type="button"
            class:active={grantPerm === 'write'}
            aria-pressed={grantPerm === 'write'}
            onclick={() => (grantPerm = 'write')}
          >
            可写
          </button>
        </div>
        <button class="btn btn-primary" class:btn-sm={layout === 'stacked'} type="button" onclick={submit} disabled={submitting || !target}>
          授权
        </button>
      </div>
    </div>
  </div>
  <!-- 兜底入口。⚠️ 放在整个 grid **外面**：塞进「给谁」那一格会让该行比「权限」行高，
       两行标签就再也对不齐了。 -->
  <button class="grant-manual-switch" type="button" onclick={() => useManual(!manual)}>
    {manual ? '← 从组织架构选择' : '找不到？直接输入账号'}
  </button>
</section>

<section class="grant-section">
  <h4>已授权 {ownGrants.length} 项</h4>
  <ul class="grant-list">
    {#each ownGrants as g (g.id)}
      <li class="grant-item">
        <div class="grant-who-pill">
          <span class="pill">{g.grantee_type === 'user' ? '用户' : '部门'}</span>
          <span class="grant-name">{g.grantee_name}</span>
          <span class="pill" class:pill-write={g.perm === 'write'}>{g.perm === 'write' ? '可写' : '可读'}</span>
        </div>
        <div class="grant-side">
          <!-- 时间只到天:`toLocaleString()` 带秒要 109.3px,会把名字挤成「产…」
               (条目内容宽 284px,改前只超 3.1px)。完整时间戳留在 title 里。 -->
          <small title={formatDateTime(g.created_at)}>{formatDate(g.created_at)}</small>
          <button class="text-button danger" type="button" onclick={() => onRevoke(g)}>收回</button>
        </div>
      </li>
    {:else}
      <li class="empty-versions">{emptyHint}</li>
    {/each}
  </ul>
</section>

{#if inheritedGrants.length > 0}
  <section class="grant-section">
    <h4>继承自所在目录 {inheritedGrants.length} 项</h4>
    <p class="grants-hint">这些授权设在目录上，目录下的文档都继承。要改请去目录的权限里改。</p>
    <ul class="grant-list">
      {#each inheritedGrants as g (g.id)}
        <li class="grant-item">
          <div class="grant-who-pill">
            <span class="pill inherited">继承</span>
            <span class="pill">{g.grantee_type === 'user' ? '用户' : '部门'}</span>
            <span class="grant-name">{g.grantee_name}</span>
            <span class="pill" class:pill-write={g.perm === 'write'}>{g.perm === 'write' ? '可写' : '可读'}</span>
          </div>
          <div class="grant-side">
            <small title={formatDateTime(g.created_at)}>{formatDate(g.created_at)}</small>
          </div>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .grant-section { display: grid; gap: 10px; }
  .grant-section + .grant-section { padding-top: 14px; border-top: 1px solid var(--color-border-weak); }
  .grant-section h4 { margin: 0; font-size: 13px; font-weight: 600; }
  .grants-hint { margin: 0; color: var(--color-text-muted); font-size: 12px; line-height: 1.6; }

  /* ── stacked(默认,308px 的文档抽屉):标签在左、两行堆叠 ──
     收口前是「88px 第一列」的两行网格,两个下拉上下对齐、看着像一列,
     但左列装的是「对象类型 / 权限」两个不相干的东西,读起来像一张 2×2 表格。
     ⚠️ 控件列必须是 `minmax(0, 1fr)` 而不是 `1fr`:部门路径的 min-content 会把整行
     撑到 386px(抽屉内容宽只有 308px),第三个控件直接被切在抽屉右边界外。
     `min-width: 0` 同时也是省略号生效的前提。 */
  .grant-form { display: grid; gap: 8px; }
  .grant-field { display: grid; grid-template-columns: 34px minmax(0, 1fr); gap: 8px; align-items: center; }
  .grant-label { font-size: 11px; color: var(--color-text-muted); }
  /* 2026-10-08 起这一格只有一个控件（组织架构选择器），不再是「类型下拉 + 输入框」两列 */
  .grant-who { min-width: 0; }
  .grant-actions { display: flex; align-items: center; justify-content: space-between; gap: 8px; }

  .grant-manual-switch {
    justify-self: start; border: 0; background: none; padding: 0;
    color: var(--color-text-muted); font-size: 11.5px; cursor: pointer;
  }
  .grant-manual-switch:hover { color: var(--color-primary-strong); text-decoration: underline; }

  /* ⚠️ 全局 `.segmented` 实测 30px,不定高就会和同行的「授权」按钮底边错位
     (仓库规矩:同一视觉行控件底边必须一致)。这里按版式定死容器高度,内部按钮
     靠默认 `align-items: stretch` 填满:inline 跟标准档 36px,stacked 跟紧凑档 32px。 */
  .grant-actions .segmented { height: 36px; box-sizing: border-box; padding: 3px; }
  .grant-form:not(.inline) .grant-actions .segmented { height: 32px; }
  .grant-actions .segmented button { display: inline-flex; align-items: center; padding: 0 12px; }

  /* stacked(文档抽屉)整组走紧凑档 32px:选择器触发框 / 手输框 / 分段 / 授权按钮同高。
     inline(目录弹窗)仍用标准档 36px,与弹窗里其它 `.field` 一致。 */
  .grant-form:not(.inline) .grant-who :global(.gt-trigger) { min-height: 32px; padding: 5px 8px; font-size: 12px; }

  /* ── inline(442px 的目录弹窗):标签在上、两组并排、按钮贴最右 ──
     宽容器里沿用「标签在左 + 按钮右对齐」的话,「权限」那一行中间会空出 240px
     (抽屉里只有 105px),看着像漏了个控件。改成仓库弹窗的常规版式:
     标签在上(13px secondary,与 `.form-stack` 同一套)、两组并排、按钮跟权限同组。 */
  .grant-form.inline { grid-template-columns: minmax(0, 1fr) auto; align-items: end; gap: 12px; }
  .grant-form.inline .grant-field { grid-template-columns: minmax(0, 1fr); gap: 6px; align-items: stretch; }
  .grant-form.inline .grant-label { font-size: 13px; font-weight: 500; color: var(--color-text-secondary); }
  .grant-form.inline .grant-actions { justify-content: flex-start; }

  .grant-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  /* ⚠️ 这条 `min-width: 0` 不是可选项,别删。
     `.grant-item` 是 grid item,默认 `min-width: auto` ⇒ 它的 **min-content 会成为轨道下限**;
     而 `.grant-name` 上的 `min-width: 0` **只让布局阶段能缩,不缩小 intrinsic min-content**
     (nowrap 文本的 min-content = 整段文字宽)。
     ⇒ 部门路径一长(部门授权的 `grantee_name` 是完整路径),整行连同上面的 h4 一起被撑到
     **550px**(抽屉内容宽只有 308px),`收回` 被推到容器外;而 `.drawer` 是 `overflow-y: auto`
     ⇒ `overflow-x` 计算成 `auto` ⇒ 抽屉里出现横向滚动条,要横拖才能点到「收回」。
     实测:308px 抽屉里名字文字超过 ~109px(≈11 字)就破 —— 很容易踩到。2026-10-08 补。 */
  .grant-item { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 8px 10px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-sm); background: var(--color-bg); min-width: 0; }
  .grant-who-pill { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .grant-side { display: flex; align-items: center; gap: 8px; flex: none; }
  .grant-side small { color: var(--color-text-muted); font-size: 11px; }
  .pill { font-size: 11px; padding: 1px 8px; border-radius: 999px; white-space: nowrap; background: var(--color-hover); color: var(--color-text-secondary); }
  .pill-write { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  /* 继承来的那些不是这篇文档自己的授权 —— 给个中性的底纹,和「可写」的主色区分开 */
  .pill.inherited { background: var(--color-border-weak); color: var(--color-text-muted); }
  /* min-width:0 是省略号生效的前提：flex 子项默认 min-width:auto，长名字会把行撑破 */
  .grant-name { font-size: 13px; font-weight: 500; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .empty-versions { padding: 12px; text-align: center; color: var(--color-text-muted); font-size: 13px; border: 1px dashed var(--color-border); border-radius: var(--radius-sm); }
</style>
