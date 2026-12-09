<script lang="ts">
  import { onMount } from 'svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { listMyApiKeys, createApiKey, revokeApiKey, deleteApiKey, revealApiKey, setApiKeyRequireApproval } from '$lib/api/api_keys';
  import type { ApiKeyView, CreatedApiKey } from '$lib/api/types';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';

  let keys = $state<ApiKeyView[]>([]);
  let loading = $state(true);

  import AgentGuideModal from './AgentGuideModal.svelte';
  import { page } from '$app/state';
  let guideOpen = $state(false);
  // 侧栏「Agent 接入」入口跳 /settings/api-keys?guide=1 —— 进页自动弹开接入指南。
  // 用 $effect 而非 onMount：已在本页时点侧栏同一路由不会重挂载，effect 仍会随 URL 变化重跑。
  $effect(() => {
    if (page.url.searchParams.get('guide') === '1') guideOpen = true;
  });

  // 创建弹窗
  let createOpen = $state(false);
  let newName = $state('');
  // 下拉里存的是「天数」,空串 = 永不过期。后端要 Unix 秒数,只在提交那一处换算。
  let newExpiresIn = $state('');
  let creating = $state(false);

  // 新 Key 明文展示弹窗
  let newKeyResult = $state<CreatedApiKey | null>(null);
  let showKeyCopied = $state(false);

  // 回显明文弹窗（列表随时查看）
  let revealKey = $state<{ id: string; name: string; key_prefix: string; key: string } | null>(null);
  let revealCopied = $state(false);
  let revealingKeyId = $state('');

  // 吊销确认弹窗
  let revokeOpen = $state(false);
  let revokeTarget = $state<ApiKeyView | null>(null);
  let revoking = $state(false);

  // 删除确认弹窗(仅已吊销的 Key 可删)
  let deleteOpen = $state(false);
  let deleteTarget = $state<ApiKeyView | null>(null);
  let deleting = $state(false);

  onMount(loadKeys);

  async function loadKeys() {
    loading = true;
    try {
      keys = (await listMyApiKeys()).data;
    } catch (error) {
      toastErr(error, '加载失败');
    } finally {
      loading = false;
    }
  }

  function openCreate() {
    newName = '';
    newExpiresIn = '';
    createOpen = true;
  }

  async function submitCreate(event: SubmitEvent) {
    event.preventDefault();
    if (!newName.trim()) {
      toast.error('名称不能为空');
      return;
    }
    creating = true;
    try {
      const days = Number(newExpiresIn);
      const expires = newExpiresIn && days > 0 ? Math.floor(Date.now() / 1000) + days * 86400 : null;
      const result = (await createApiKey(newName.trim(), expires)).data;
      createOpen = false;
      newKeyResult = result;
      await loadKeys(); // 重新拉列表，拿真实 can_reveal（新 Key 必有加密列）
    } catch (error) {
      toastErr(error, '创建失败');
    } finally {
      creating = false;
    }
  }

  async function copyKey() {
    if (!newKeyResult) return;
    showKeyCopied = await copyText(newKeyResult.key);
    setTimeout(() => (showKeyCopied = false), 2000);
  }

  /** 列表「查看」：调后端解密回显明文，弹窗展示 + 可复制。 */
  async function openReveal(key: ApiKeyView) {
    revealingKeyId = key.id;
    try {
      const r = await revealApiKey(key.id);
      revealKey = { id: key.id, name: key.name, key_prefix: key.key_prefix, key: r.data.key };
      revealCopied = false;
    } catch (error) {
      toastErr(error, '查看失败');
    } finally {
      revealingKeyId = '';
    }
  }

  async function copyRevealedKey() {
    if (!revealKey) return;
    revealCopied = await copyText(revealKey.key);
    setTimeout(() => (revealCopied = false), 2000);
  }

  function openRevoke(key: ApiKeyView) {
    revokeTarget = key;
    revokeOpen = true;
  }

  async function confirmRevoke() {
    if (!revokeTarget) return;
    revoking = true;
    try {
      await revokeApiKey(revokeTarget.id);
      revokeOpen = false;
      revokeTarget = null;
      await loadKeys();
    } catch (error) {
      toastErr(error, '吊销失败');
    } finally {
      revoking = false;
    }
  }

  function openDelete(key: ApiKeyView) {
    deleteTarget = key;
    deleteOpen = true;
  }

  async function confirmDelete() {
    if (!deleteTarget) return;
    deleting = true;
    try {
      await deleteApiKey(deleteTarget.id);
      keys = keys.filter((k) => k.id !== deleteTarget!.id);
      deleteOpen = false;
      deleteTarget = null;
    } catch (error) {
      toastErr(error, '删除失败');
    } finally {
      deleting = false;
    }
  }

  // L2 高危变更审批开关（无人值守场景）：开启后该 Key 改任务负责人/截止时间/预估工时会
  // 挂起成审批单（变更不落库），由你在「审批」页或通知里批准后生效。
  let togglingKeyId = $state('');

  async function toggleRequireApproval(key: ApiKeyView) {
    const next = !key.require_approval_for_high_risk;
    togglingKeyId = key.id;
    try {
      await setApiKeyRequireApproval(key.id, next);
      keys = keys.map((k) => (k.id === key.id ? { ...k, require_approval_for_high_risk: next } : k));
      toast.success(next ? `已开启「${key.name}」的高危变更审批` : `已关闭「${key.name}」的高危变更审批`);
    } catch (error) {
      toastErr(error, '设置失败');
    } finally {
      togglingKeyId = '';
    }
  }

  function statusBadge(key: ApiKeyView): { label: string; cls: string } {
    if (key.revoked_at) return { label: '已吊销', cls: 'badge-revoked' };
    if (key.expires_at && new Date(key.expires_at) < new Date()) return { label: '已过期', cls: 'badge-expired' };
    return { label: '有效', cls: 'badge-active' };
  }

  function formatDate(value: string | null): string {
    if (!value) return '—';
    const d = new Date(value);
    return d.toLocaleString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
  }
</script>

<PageHeader title="API Key">
  {#snippet actions()}
    <button class="btn btn-secondary btn-sm" onclick={() => { guideOpen = true; }}>Agent 接入指南</button>
    <button class="btn btn-primary btn-sm" onclick={openCreate}>＋ 创建 API Key</button>
  {/snippet}
</PageHeader>

<AgentGuideModal open={guideOpen} onClose={() => (guideOpen = false)} />

{#if loading}
  <LoadingState label="正在加载…" />
{:else if keys.length === 0}
  <EmptyState title="还没有 API Key" icon="key" />
{:else}
  <div class="table-wrap">
    <table class="key-table">
      <thead>
        <tr>
          <th>名称</th>
          <th>前缀</th>
          <th>状态</th>
          <th title="开启后该 Key 改任务负责人/截止时间/预估工时会挂起待审批（无人值守场景用）">高危审批</th>
          <th>上次使用</th>
          <th>过期</th>
          <th>创建于</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each keys as key (key.id)}
          {@const s = statusBadge(key)}
          <tr class={key.revoked_at ? 'row-disabled' : ''}>
            <td>{key.name}</td>
            <td class="mono">{key.key_prefix}…</td>
            <td>
              <span class="badge {s.cls}">{s.label}</span>
            </td>
            <td>
              <label class="switch" title={key.require_approval_for_high_risk ? '高危变更需审批（点击关闭）' : '高危变更直接生效（点击开启审批）'}>
                <input
                  type="checkbox"
                  checked={key.require_approval_for_high_risk}
                  disabled={!!key.revoked_at || togglingKeyId === key.id}
                  onchange={() => toggleRequireApproval(key)}
                />
                <span class="slider"></span>
              </label>
            </td>
            <td>{formatDate(key.last_used_at)}</td>
            <td>{formatDate(key.expires_at)}</td>
            <td>{formatDate(key.created_at)}</td>
            <td class="actions">
              {#if key.can_reveal}
                <button class="btn btn-sm" onclick={() => openReveal(key)} disabled={revealingKeyId === key.id}>
                  {revealingKeyId === key.id ? '查看中…' : '查看'}
                </button>
              {/if}
              {#if !key.revoked_at}
                <button class="btn btn-sm btn-danger" onclick={() => openRevoke(key)}>吊销</button>
              {:else}
                <button class="btn btn-sm btn-danger" onclick={() => openDelete(key)}>删除</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<!-- 创建弹窗 -->
<Modal open={createOpen} title="创建 API Key" width={460} onClose={() => (createOpen = false)}>
  <form id="key-create-form" class="form-stack" onsubmit={submitCreate}>
    <label>
      <span>名称</span>
      <input class="field" bind:value={newName} placeholder="例如：CI 流水线 / 周报 Agent" maxlength="120" />
    </label>
    <label>
      <span>有效期</span>
      <Dropdown
        value={newExpiresIn}
        options={[
          { value: '', label: '永不过期' },
          { value: '30', label: '30 天' },
          { value: '90', label: '90 天' },
          { value: '365', label: '1 年' }
        ]}
        ariaLabel="有效期"
        class="boxed"
        onselect={(value) => (newExpiresIn = value)}
      />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (createOpen = false)}>取消</button>
    <button class="btn btn-primary" type="submit" form="key-create-form" disabled={creating}>
      {creating ? '创建中…' : '创建'}
    </button>
  {/snippet}
</Modal>

<!-- 新 Key 明文展示（之后也能在列表里随时查看/复制） -->
<Modal open={!!newKeyResult} title="API Key 已创建" onClose={() => (newKeyResult = null)}>
  {#if newKeyResult}
    <div class="key-display">
      <button
        type="button"
        class="mono key-copy"
        onclick={copyKey}
        title="点击复制"
      >{newKeyResult.key}</button>
      <button class="btn btn-secondary" onclick={copyKey} title={showKeyCopied ? '已复制 Key' : '复制 Key'} aria-label="复制 Key">
        <Icon name={showKeyCopied ? 'check' : 'copy'} size={14} />
      </button>
    </div>
    <small class="hint">名称：{newKeyResult.name} · 前缀：<code class="mono">{newKeyResult.key_prefix}…</code></small>
  {/if}
  {#snippet footer()}
    <button class="btn btn-primary" onclick={() => (newKeyResult = null)} title="明文随时可在列表点「查看」重新获取">我已保存</button>
  {/snippet}
</Modal>

<!-- 回显明文弹窗（列表「查看」） -->
<Modal open={!!revealKey} title="API Key 明文" onClose={() => (revealKey = null)}>
  {#if revealKey}
    <p class="warning"><Icon name="alert" size={14} /> 明文只在你自己的屏幕上展示，请勿截图或外发 —— 任何人拿到它都能以你的身份调用 API。</p>
    <div class="key-display">
      <button
        type="button"
        class="mono key-copy"
        onclick={copyRevealedKey}
        title="点击复制"
      >{revealKey.key}</button>
      <button class="btn btn-secondary" onclick={copyRevealedKey} title={revealCopied ? '已复制 Key' : '复制 Key'} aria-label="复制 Key">
        <Icon name={revealCopied ? 'check' : 'copy'} size={14} />
      </button>
    </div>
    <small class="hint">名称：{revealKey.name} · 前缀：<code class="mono">{revealKey.key_prefix}…</code></small>
  {/if}
  {#snippet footer()}
    <button class="btn btn-primary" onclick={() => (revealKey = null)}>关闭</button>
  {/snippet}
</Modal>

<!-- 吊销确认 -->
<Modal open={revokeOpen} title="确认吊销" onClose={() => (revokeOpen = false)}>
  {#if revokeTarget}
    <p>确定要吊销 API Key <strong>{revokeTarget.name}</strong>（<code class="mono">{revokeTarget.key_prefix}…</code>）吗？</p>
    <p class="hint">吊销后该 Key 立即失效，不可撤销。</p>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (revokeOpen = false)}>取消</button>
    <button class="btn btn-secondary danger" onclick={confirmRevoke} disabled={revoking}>
      {revoking ? '吊销中…' : '确认吊销'}
    </button>
  {/snippet}
</Modal>

<!-- 删除确认(仅已吊销) -->
<Modal open={deleteOpen} title="确认删除" onClose={() => (deleteOpen = false)}>
  {#if deleteTarget}
    <p>确定要删除已吊销的 API Key <strong>{deleteTarget.name}</strong>（<code class="mono">{deleteTarget.key_prefix}…</code>）吗？</p>
    <p class="hint">删除后该 Key 从列表移除，不可撤销；历史操作仍可在审计日志追溯。</p>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" onclick={() => (deleteOpen = false)}>取消</button>
    <button class="btn btn-secondary danger" onclick={confirmDelete} disabled={deleting}>
      {deleting ? '删除中…' : '确认删除'}
    </button>
  {/snippet}
</Modal>

<style>
  .hint { color: var(--color-text-muted); font-size: 13px; margin: 0; }
  .table-wrap { overflow-x: auto; }
  .key-table { width: 100%; border-collapse: collapse; font-size: 13px; }
  .key-table th { text-align: left; padding: 10px 8px; color: var(--color-text-muted); font-weight: 500; border-bottom: 1px solid var(--color-border); }
  .key-table td { padding: 10px 8px; border-bottom: 1px solid var(--color-border-weak); }
  .row-disabled td { color: var(--color-text-muted); }
  .mono { font-family: var(--font-mono); font-size: 12px; }
  .badge { display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 12px; font-weight: 500; }
  .badge-active { background: var(--color-surface-sunken); color: var(--color-primary-strong); }
  .badge-expired { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .badge-revoked { background: var(--color-surface-sunken); color: var(--color-text-muted); }
  .actions { text-align: right; }
  /* switch 控件：与「个人设置」页同款（隐藏 checkbox，画滑块） */
  .switch { position: relative; display: inline-block; width: 36px; height: 20px; flex: none; cursor: pointer; }
  .switch input { position: absolute; opacity: 0; width: 0; height: 0; }
  .switch .slider {
    position: absolute; inset: 0; border-radius: 999px; cursor: pointer;
    background: var(--color-border); transition: background-color var(--transition-fast);
  }
  .switch .slider::before {
    content: ''; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px;
    border-radius: 50%; background: #fff; box-shadow: 0 1px 2px rgba(15, 23, 42, 0.2);
    transition: transform var(--transition-fast);
  }
  .switch input:checked + .slider { background: var(--color-primary); }
  .switch input:checked + .slider::before { transform: translateX(16px); }
  .switch input:disabled + .slider { opacity: 0.5; cursor: not-allowed; }
  .switch input:focus-visible + .slider { outline: 2px solid var(--color-primary); outline-offset: 2px; }
  .warning { color: var(--color-warning); background: color-mix(in srgb, var(--color-warning) 12%, transparent); border: 1px solid var(--color-border-weak); padding: 10px 14px; border-radius: var(--radius-md); margin: 0 0 12px; }
  .warning :global(svg) { vertical-align: -2px; margin-right: 4px; }
  .key-display { display: flex; gap: 8px; align-items: center; padding: 12px; background: var(--color-surface-sunken); border-radius: var(--radius-md); border: 1px dashed var(--color-border); margin: 12px 0; }
  .key-display .key-copy { flex: 1; font-size: 12px; word-break: break-all; cursor: pointer; user-select: all; border: 0; background: none; padding: 0; text-align: left; color: inherit; }
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
  /* 首次接入提示条：页内 banner，点「打开接入指南」才开新窗口（浏览器会拦无手势的自动 window.open） */
  .guide-tip { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; padding: 10px 14px; margin-bottom: 14px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); background: var(--color-surface-sunken); }
  .guide-tip span { flex: 1; min-width: 240px; font-size: 13px; color: var(--color-text-secondary); }
  @media (max-width: 720px) {
    .key-table thead { display: none; }
    .key-table tbody tr { display: grid; gap: 4px; padding: 10px 0; border-bottom: 1px solid var(--color-border-weak); }
  }
</style>
