<script lang="ts">
  // 邀请链接弹窗:生成指定部门的邀请链接 + 列出现有链接。
  // 入口在部门详情页——departmentId 由页面上下文传入,不需要下拉选择。
  import { createInvite, listInvites, revokeInvite, type InviteLink } from '$lib/api/invites';
  import Modal from '$lib/components/Modal.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import Icon from '$lib/components/icons/Icon.svelte';

  let { open = false, onClose, departmentId }: { open?: boolean; onClose?: () => void; departmentId: string } = $props();

  let label = $state('');
  // 名额默认 1:邀请链接默认一次性,批量入职时才显式调到人数。
  let maxUses = $state(1);
  let creating = $state(false);
  let generatedUrl = $state('');
  let invites = $state<InviteLink[]>([]);
  let loading = $state(false);

  // 备注在 UI 层必填：空备注生成的链接在列表里只能显示「未备注」，事后分不清发给谁。
  const trimmedLabel = $derived(label.trim());
  const labelMissing = $derived(trimmedLabel.length === 0);

  type InviteStatus = 'valid' | 'used' | 'expired' | 'revoked';
  function statusOf(invite: InviteLink): InviteStatus {
    if (invite.revoked_at) return 'revoked';
    // 名额用完优先于过期:用户看到「已用完」才知道要重新生成,而不是等 7 天后自动过期。
    if (invite.use_count >= invite.max_uses) return 'used';
    if (new Date(invite.expires_at).getTime() <= Date.now()) return 'expired';
    return 'valid';
  }
  const statusMeta: Record<InviteStatus, { text: string; className: string }> = {
    valid: { text: '有效', className: 'is-valid' },
    used: { text: '已用完', className: 'is-used' },
    expired: { text: '已过期', className: 'is-expired' },
    revoked: { text: '已吊销', className: 'is-revoked' }
  };

  const inviteUrl = (token: string) => `${window.location.origin}/invite/${token}`;

  async function load() {
    loading = true;
    try {
      invites = (await listInvites()).data.items;
    } catch (error) {
      toastErr(error, '邀请链接加载失败');
    } finally {
      loading = false;
    }
  }

  // 每次打开弹窗时刷新列表,并清掉上一次生成的结果
  $effect(() => {
    if (open) {
      generatedUrl = '';
      void load();
    }
  });

  async function submitCreate(event: SubmitEvent) {
    event.preventDefault();
    if (labelMissing) {
      toast.error('请先填写备注，标明这条链接发给谁');
      return;
    }
    creating = true;
    try {
      const created = (await createInvite(trimmedLabel, departmentId, maxUses)).data;
      invites = [created, ...invites];
      generatedUrl = inviteUrl(created.token);
      label = '';
      maxUses = 1;
    } catch (error) {
      toastErr(error, '生成邀请链接失败');
    } finally {
      creating = false;
    }
  }

  // 列表里每条链接各有一个复制按钮,按邀请 id 记状态,别让 A 的反馈跑到 B 上。
  let copied = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;
  async function copyLink(key: string, url: string) {
    const ok = await copyText(url);
    copied = ok ? key : `!${key}`;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => (copied = null), 1600);
  }
  const copyIcon = (key: string) =>
    copied === key ? 'check' : copied === `!${key}` ? 'alert' : 'copy';
  const copyTitle = (key: string, base: string) =>
    copied === key ? '已复制' : copied === `!${key}` ? '复制失败，请手动选择' : base;

  async function revoke(invite: InviteLink) {
    if (!(await confirmDialog({ title: '吊销邀请链接', message: `确定吊销${invite.label ? `「${invite.label}」` : '这条'}邀请链接吗？吊销后链接立即失效。`, confirmLabel: '吊销', danger: true }))) return;
    try {
      const updated = (await revokeInvite(invite.id)).data;
      invites = invites.map((item) => (item.id === invite.id ? updated : item));
    } catch (error) {
      toastErr(error, '吊销失败');
    }
  }
</script>

<Modal {open} title="生成邀请链接" width={640} onClose={() => onClose?.()}>
  <div class="invite-sections">
    <form class="invite-create" onsubmit={submitCreate}>
      <input class="field" bind:value={label} required placeholder="备注（必填，如：前端组 10 月入职）" aria-label="邀请链接备注" aria-invalid={labelMissing} />
      <label class="uses-field" title="这条链接最多能让几个人进来">
        <span>名额</span>
        <input class="field uses" type="number" min="1" max="50" bind:value={maxUses} aria-label="可用名额" />
      </label>
      <button class="btn btn-primary" type="submit" disabled={creating || labelMissing}>
        {creating ? '生成中…' : '生成邀请链接'}
      </button>
    </form>
    {#if generatedUrl}
      <div class="generated">
        <code class="generated-url">{generatedUrl}</code>
        <button class="btn btn-secondary btn-sm" type="button" onclick={() => void copyLink('generated', generatedUrl)} title={copyTitle('generated', '复制邀请链接')} aria-label="复制邀请链接">
          <Icon name={copyIcon('generated')} size={14} />
        </button>
      </div>
    {/if}

    <h3>我创建的邀请链接</h3>
    {#if loading}
      <p class="muted">正在加载…</p>
    {:else if invites.length}
      <ul class="invite-list">
        {#each invites as invite (invite.id)}
          {@const status = statusOf(invite)}
          <li class="invite-row">
            <div class="invite-info">
              <div class="invite-top">
                <strong>{invite.label || '未备注'}</strong>
                <span class="invite-badge {statusMeta[status].className}">{statusMeta[status].text}</span>
              </div>
              <span class="muted">
                创建于 {new Date(invite.created_at).toLocaleString()} ·
                {new Date(invite.expires_at).toLocaleString()} 过期 · 已使用 {invite.use_count}/{invite.max_uses} 次{#if invite.last_consumed_by_name} · 最近：{invite.last_consumed_by_name}{/if}
              </span>
            </div>
            {#if status === 'valid'}
              <div class="invite-actions">
                <button class="btn btn-sm btn-muted" type="button" onclick={() => void copyLink(invite.id, inviteUrl(invite.token))} title={copyTitle(invite.id, '复制邀请链接')} aria-label="复制邀请链接">
                  <Icon name={copyIcon(invite.id)} size={14} />
                </button>
                <button class="btn btn-sm btn-danger" type="button" onclick={() => void revoke(invite)}>吊销</button>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <EmptyState title="还没有邀请链接" size="sm" />
    {/if}
  </div>
</Modal>

<style>
  /* minmax(0, 1fr):grid 隐式 auto 轨道会以子项 max-content 为上限,整行 nowrap 的链接会把弹窗撑出横向滚动;
     显式 0 最小值把宽度约束压给子项,.generated-url 的 min-width:0 + ellipsis 才有机会生效。 */
  .invite-sections { display: grid; gap: 14px; grid-template-columns: minmax(0, 1fr); }
  .invite-create { display: flex; gap: 8px; align-items: center; }
  .invite-create .field { flex: 1; min-width: 0; }
  .invite-create .btn { flex: none; white-space: nowrap; }
  .uses-field { flex: none; display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--color-text-secondary); white-space: nowrap; }
  .invite-create .uses { flex: none; width: 68px; }
  .generated { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border: 1px solid var(--color-border); border-radius: var(--radius-md); background: var(--color-hover); }
  .generated-url { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; color: var(--color-text-secondary); }
  h3 { margin: 2px 0 0; font-size: 13px; font-weight: 500; color: var(--color-text-secondary); }
  .invite-list { list-style: none; margin: 0; padding: 0; display: grid; }
  .invite-row { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-bottom: 1px solid var(--color-border-weak); }
  .invite-row:last-child { border-bottom: 0; }
  .invite-info { flex: 1; min-width: 0; display: grid; gap: 3px; }
  .invite-top { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .invite-top strong { font-size: 13px; font-weight: 500; color: var(--color-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .invite-badge { flex: none; border-radius: 999px; padding: 1px 8px; font-size: 12px; }
  .invite-badge.is-valid { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); }
  .invite-badge.is-used { background: var(--color-hover); color: var(--color-text-secondary); }
  .invite-badge.is-expired { background: var(--color-hover); color: var(--color-text-muted); }
  .invite-badge.is-revoked { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .invite-actions { flex: none; display: flex; gap: 4px; }
  .muted { color: var(--color-text-muted); font-size: 12px; }
</style>
