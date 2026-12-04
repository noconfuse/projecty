<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listWebhooks, createWebhook, updateWebhook, deleteWebhook, testWebhook } from '$lib/api/webhooks';
  import { listAllProjects } from '$lib/api/projects';
  import { confirmDialog } from '$lib/features/ui/dialog.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import Modal from '$lib/components/Modal.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import type { ProjectView, WebhookSubscription } from '$lib/api/types';

  let webhooks = $state<WebhookSubscription[]>([]);
  let projects = $state<ProjectView[]>([]);
  let loading = $state(true);
  let showCreate = $state(false);

  // 创建表单
  let form = $state({ channel_type: 'feishu', url: '', secret: '', project_ids: [] as string[], events: [] as string[] });
  let submitting = $state(false);
  let testingId = $state<string | null>(null);
  let deletingId = $state<string | null>(null);

  // 编辑表单：URL 与平台不可改（换地址 = 新建订阅，保证创建告警覆盖所有外推通道）
  let editing = $state<WebhookSubscription | null>(null);
  let editForm = $state({ secret: '', clearSecret: false, is_active: true, project_ids: [] as string[], events: [] as string[] });
  let saving = $state(false);

  // IM 平台预设：URL 前缀由后端强校验，这里只做输入引导
  const CHANNELS = [
    {
      value: 'feishu',
      label: '飞书群机器人',
      placeholder: 'https://open.feishu.cn/open-apis/bot/v2/hook/xxx',
      hasSecret: true,
      urlHint: '群聊 → 设置 → 群机器人 → 添加机器人 → 自定义机器人，复制 Webhook 地址粘贴到这里',
    },
    {
      value: 'wecom',
      label: '企业微信群机器人',
      placeholder: 'https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=xxx',
      hasSecret: false,
      urlHint: '群聊 → 聊天设置 → 消息推送，复制 Webhook 地址粘贴到这里',
    },
    {
      value: 'dingtalk',
      label: '钉钉群机器人',
      placeholder: 'https://oapi.dingtalk.com/robot/send?access_token=xxx',
      hasSecret: true,
      urlHint: '群聊 → 群设置 → 机器人 → 添加机器人 → 自定义，复制 Webhook 地址粘贴到这里',
    },
    {
      value: 'generic',
      label: '自定义 Webhook',
      placeholder: 'https://your-server.com/hooks/projecty',
      hasSecret: true,
    },
  ];
  const CHANNEL_LABELS: Record<string, string> = { feishu: '飞书', wecom: '企业微信', dingtalk: '钉钉', generic: '自定义' };

  const channelOf = $derived(CHANNELS.find(c => c.value === form.channel_type) ?? CHANNELS[0]);
  const channelHasSecret = (channel: string) => CHANNELS.find(c => c.value === channel)?.hasSecret ?? true;

  const ALLOWED_EVENTS = [
    { value: 'task.created', label: '任务创建' },
    { value: 'task.status_changed', label: '任务状态变更' },
    { value: 'task.commented', label: '任务被评论' },
    { value: 'task.assigned', label: '任务被指派' },
    { value: 'task.review_requested', label: '请求评审' },
    { value: 'task.mentioned', label: '任务提及' },
    { value: 'task.deleted', label: '任务删除' },
    { value: 'task.unblocked', label: '前置完成·可开工' },
    { value: 'task.reblocked', label: '前置回退·再阻塞' },
    { value: 'task.parent_ready', label: '子任务全部完成' },
    { value: 'alert.raised', label: '风险告警' },
  ];
  // 默认推荐：同步到 IM 群最有价值的三类事件
  const DEFAULT_EVENTS = ['task.status_changed', 'task.review_requested', 'alert.raised'];
  const eventLabel = (v: string) => ALLOWED_EVENTS.find((e) => e.value === v)?.label ?? v;

  async function load() {
    loading = true;
    try {
      const [whRes, projRes] = await Promise.all([
        listWebhooks(),
        listAllProjects().catch(() => [] as ProjectView[])
      ]);
      webhooks = whRes.data;
      projects = projRes;
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '加载失败');
    } finally {
      loading = false;
    }
  }

  onMount(load);

  function openCreate() {
    showCreate = true;
    form = { channel_type: 'feishu', url: '', secret: '', project_ids: [], events: [...DEFAULT_EVENTS] };
  }

  function closeCreate() {
    showCreate = false;
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!form.url.trim()) { toast.error('URL 不能为空'); return; }
    if (!form.events.length) { toast.error('至少订阅一个事件类型'); return; }
    submitting = true;
    try {
      const input = {
        channel_type: form.channel_type,
        url: form.url.trim(),
        events: form.events,
        project_ids: form.project_ids,
        ...(channelOf.hasSecret && form.secret.trim() ? { secret: form.secret.trim() } : {})
      };
      const res = await createWebhook(input);
      webhooks = [res.data, ...webhooks];
      closeCreate();
      toast.success('Webhook 订阅已创建');
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '创建失败');
    } finally {
      submitting = false;
    }
  }

  function toggleIn(list: string[], value: string): string[] {
    return list.includes(value) ? list.filter(v => v !== value) : [...list, value];
  }

  function openEdit(wh: WebhookSubscription) {
    editing = wh;
    editForm = { secret: '', clearSecret: false, is_active: wh.is_active, project_ids: [...wh.project_ids], events: [...wh.events] };
  }

  function closeEdit() {
    editing = null;
  }

  async function submitEdit(event: SubmitEvent) {
    event.preventDefault();
    if (!editing) return;
    if (!editForm.events.length) { toast.error('至少订阅一个事件类型'); return; }
    saving = true;
    try {
      const input: { events: string[]; project_ids: string[]; is_active: boolean; secret?: string } = {
        events: editForm.events,
        project_ids: editForm.project_ids,
        is_active: editForm.is_active,
      };
      // secret 三态：清除 > 轮换 > 留空不变（企业微信无加签机制，不下发）
      if (channelHasSecret(editing.channel_type)) {
        if (editForm.clearSecret) input.secret = '';
        else if (editForm.secret.trim()) input.secret = editForm.secret.trim();
      }
      const res = await updateWebhook(editing.id, input);
      webhooks = webhooks.map(w => (w.id === editing!.id ? res.data : w));
      closeEdit();
      toast.success('订阅已更新');
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '更新失败');
    } finally {
      saving = false;
    }
  }

  async function remove(id: string) {
    if (!(await confirmDialog({ title: '删除 Webhook 订阅', message: '确定删除此订阅吗？该地址将不再接收事件推送。', confirmLabel: '删除', danger: true }))) return;
    deletingId = id;
    try {
      await deleteWebhook(id);
      webhooks = webhooks.filter(w => w.id !== id);
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '删除失败');
    } finally {
      deletingId = null;
    }
  }

  async function test(id: string) {
    testingId = id;
    try {
      await testWebhook(id);
      toast.success('测试推送已触发，请检查群消息或你的 Webhook 端点');
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '测试推送失败');
    } finally {
      testingId = null;
    }
  }

  function projectsLabel(ids: string[]): string {
    if (ids.length === 0) return '全部项目';
    const keys = ids.map(id => projects.find(p => p.id === id)?.project_key ?? id.slice(0, 8));
    if (keys.length <= 2) return keys.join('、');
    return `${keys.slice(0, 2).join('、')} 等 ${keys.length} 个项目`;
  }
</script>

<PageHeader title="Webhook" description="把项目事件推送到外部服务">
  {#snippet actions()}
    <button class="btn btn-primary btn-sm" onclick={openCreate}>＋ 新建订阅</button>
  {/snippet}
</PageHeader>

{#if loading}
  <p class="hint">加载中…</p>
{:else if webhooks.length === 0}
  <EmptyState title="还没有 Webhook 订阅" icon="bell" />
{:else}
  <div class="webhook-list">
    {#each webhooks as wh (wh.id)}
      <div class="webhook-item">
        <div class="wh-main">
          <div class="wh-url" title={wh.url}>{wh.url}</div>
          <div class="wh-meta">
            <span class="wh-tag channel">{CHANNEL_LABELS[wh.channel_type] ?? wh.channel_type}</span>
            <span class="wh-tag project">{projectsLabel(wh.project_ids)}</span>
            <span class="wh-tag">{wh.events.length} 个事件</span>
            {#if wh.secret_masked}<span class="wh-tag secret"><Icon name="key" size={11} /> 已加签</span>{/if}
            <span class="wh-tag" class:active={wh.is_active}>{wh.is_active ? '● 激活' : '○ 已停用'}</span>
          </div>
          <div class="wh-events">
            {#each wh.events as ev (ev)}<span class="ev-chip">{eventLabel(ev)}</span>{/each}
          </div>
        </div>
        <div class="wh-actions">
          <button
            class="btn-sm icon-btn btn-muted"
            type="button"
            onclick={() => test(wh.id)}
            disabled={testingId === wh.id}
            title={testingId === wh.id ? '推送中…' : '测试推送'}
            aria-label="测试推送"
          ><Icon name="send" size={14} /></button>
          <button
            class="btn-sm icon-btn btn-muted"
            type="button"
            onclick={() => openEdit(wh)}
            title="编辑"
            aria-label="编辑"
          ><Icon name="pencil" size={14} /></button>
          <button
            class="btn-sm icon-btn btn-danger"
            type="button"
            onclick={() => remove(wh.id)}
            disabled={deletingId === wh.id}
            title={deletingId === wh.id ? '删除中…' : '删除'}
            aria-label="删除"
          ><Icon name="trash" size={14} /></button>
        </div>
      </div>
    {/each}
  </div>
{/if}

<Modal open={showCreate} title="新建 Webhook 订阅" width={640} onClose={closeCreate}>
  <form id="webhook-create-form" class="form-stack" onsubmit={submit}>
    <div class="field-group">
      <span class="field-group-label">推送到</span>
      <div class="channel-tabs" role="tablist" aria-label="推送平台">
        {#each CHANNELS as c (c.value)}
          <button
            type="button"
            role="tab"
            aria-selected={form.channel_type === c.value}
            class="channel-tab"
            class:on={form.channel_type === c.value}
            onclick={() => (form.channel_type = c.value)}
          >{c.label}</button>
        {/each}
      </div>
    </div>
    <label>
      <span>{form.channel_type === 'generic' ? '回调 URL' : '机器人 Webhook 地址'}</span>
      <input class="field" type="url" bind:value={form.url} placeholder={channelOf.placeholder} />
      {#if form.channel_type !== 'generic'}
        <span class="field-hint">{channelOf.urlHint}</span>
      {/if}
    </label>
    {#if channelOf.hasSecret}
      <label>
        <span>{form.channel_type === 'generic' ? '签名密钥（可选）' : '加签密钥（可选）'}</span>
        <input class="field" type="text" bind:value={form.secret} placeholder="留空则不加签" />
      </label>
    {/if}
    <label>
      <span>订阅项目</span>
      {#if projects.length === 0}
        <span class="field-hint">暂无可选项目，默认订阅全部项目</span>
      {:else}
        <div class="proj-chips">
          <button
            type="button"
            class="proj-chip"
            class:on={form.project_ids.length === 0}
            onclick={() => (form.project_ids = [])}
          >全部</button>
          {#each projects as p (p.id)}
            <button
              type="button"
              class="proj-chip"
              class:on={form.project_ids.includes(p.id)}
              title={p.name}
              onclick={() => (form.project_ids = toggleIn(form.project_ids, p.id))}
            >{p.project_key}</button>
          {/each}
        </div>
      {/if}
    </label>
    <label>
      <span>事件类型（至少选一个）</span>
      <div class="event-grid">
        {#each ALLOWED_EVENTS as ev (ev.value)}
          <label class="ev-check">
            <input type="checkbox" checked={form.events.includes(ev.value)} onchange={() => (form.events = toggleIn(form.events, ev.value))} />
            <span class="ev-check-val">{ev.label}</span>
            <code>{ev.value}</code>
          </label>
        {/each}
      </div>
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={closeCreate} disabled={submitting}>取消</button>
    <button class="btn btn-primary" type="submit" form="webhook-create-form" disabled={submitting}>{submitting ? '创建中…' : '创建订阅'}</button>
  {/snippet}
</Modal>

<Modal open={editing !== null} title="编辑 Webhook 订阅" width={640} onClose={closeEdit}>
  {#if editing}
    <form id="webhook-edit-form" class="form-stack" onsubmit={submitEdit}>
      <div class="field-group">
        <span class="field-group-label">推送到</span>
        <div class="edit-target">
          <span class="wh-tag channel">{CHANNEL_LABELS[editing.channel_type] ?? editing.channel_type}</span>
          <span class="edit-url" title={editing.url}>{editing.url}</span>
        </div>
        <span class="field-hint">地址与平台不可修改；如需更换，请新建订阅后删除此条</span>
      </div>
      {#if channelHasSecret(editing.channel_type)}
        <label>
          <span>加签密钥</span>
          <input
            class="field"
            type="text"
            bind:value={editForm.secret}
            placeholder={editing.secret_masked ? '已设置，留空保持不变' : '未设置，输入以启用加签'}
            disabled={editForm.clearSecret}
          />
          {#if editing.secret_masked}
            <label class="inline-check">
              <input type="checkbox" bind:checked={editForm.clearSecret} />
              <span>清除加签</span>
            </label>
          {/if}
        </label>
      {/if}
      <label>
        <span>订阅项目</span>
        {#if projects.length === 0}
          <span class="field-hint">暂无可选项目，默认订阅全部项目</span>
        {:else}
          <div class="proj-chips">
            <button
              type="button"
              class="proj-chip"
              class:on={editForm.project_ids.length === 0}
              onclick={() => (editForm.project_ids = [])}
            >全部</button>
            {#each projects as p (p.id)}
              <button
                type="button"
                class="proj-chip"
                class:on={editForm.project_ids.includes(p.id)}
                title={p.name}
                onclick={() => (editForm.project_ids = toggleIn(editForm.project_ids, p.id))}
              >{p.project_key}</button>
            {/each}
          </div>
        {/if}
      </label>
      <label>
        <span>事件类型（至少选一个）</span>
        <div class="event-grid">
          {#each ALLOWED_EVENTS as ev (ev.value)}
            <label class="ev-check">
              <input type="checkbox" checked={editForm.events.includes(ev.value)} onchange={() => (editForm.events = toggleIn(editForm.events, ev.value))} />
              <span class="ev-check-val">{ev.label}</span>
              <code>{ev.value}</code>
            </label>
          {/each}
        </div>
      </label>
      <label class="inline-check">
        <input type="checkbox" bind:checked={editForm.is_active} />
        <span>启用此订阅</span>
      </label>
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={closeEdit} disabled={saving}>取消</button>
    <button class="btn btn-primary" type="submit" form="webhook-edit-form" disabled={saving}>{saving ? '保存中…' : '保存'}</button>
  {/snippet}
</Modal>

<style>
  .hint { color: var(--color-text-muted); font-size: 13px; margin: 0; }

  .webhook-list { display: grid; gap: 8px; margin-bottom: 16px; }
  .webhook-item { display: grid; grid-template-columns: 1fr auto; gap: 16px; padding: 14px 16px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); background: var(--color-surface-sunken); }
  .wh-main { display: grid; gap: 6px; min-width: 0; }
  .wh-url { font-family: var(--font-mono); font-size: 13px; font-weight: 500; color: var(--color-primary-strong); word-break: break-all; }
  .wh-meta { display: flex; flex-wrap: wrap; gap: 6px; }
  .wh-tag { font-size: 11px; padding: 2px 8px; border-radius: 999px; background: var(--color-surface); color: var(--color-text-muted); border: 1px solid var(--color-border-weak); }
  .wh-tag.channel { background: color-mix(in srgb, var(--type-teal) 14%, transparent); color: var(--type-teal); border-color: transparent; font-weight: 600; }
  .wh-tag.project { background: color-mix(in srgb, var(--color-primary) 10%, transparent); color: var(--color-primary-strong); border-color: transparent; }
  .wh-tag.secret { display: inline-flex; align-items: center; gap: 3px; background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); border-color: transparent; }
  .wh-tag.active { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); border-color: transparent; }
  .wh-events { display: flex; flex-wrap: wrap; gap: 4px; }
  .ev-chip { font-size: 11px; padding: 1px 6px; border-radius: 3px; background: var(--color-hover); color: var(--color-text-muted); font-family: var(--font-mono); }
  .wh-actions { display: flex; gap: 6px; align-self: center; }

  /* 弹窗表单:标签文字用 span 包 —— 与全站其余弹窗表单同一写法。
     ⚠️ 这里必须用 > 收窄:事件类型那组是 <label class="ev-check"> 嵌套 label,
     用后代选择器会把 .ev-check-val 也染成 secondary + 500。 */
  .form-stack > label > span { color: var(--color-text-secondary); font-weight: 500; }
  .field-hint { font-size: 12px; color: var(--color-text-muted); font-weight: 400; }

  /* 平台 tab 切换（替代下拉） */
  .field-group { display: grid; gap: 8px; }
  .field-group-label { color: var(--color-text-secondary); font-weight: 500; }
  .channel-tabs { display: flex; gap: 4px; padding: 3px; background: var(--color-hover); border-radius: var(--radius-sm); }
  .channel-tab { flex: 1; padding: 6px 10px; border: none; border-radius: calc(var(--radius-sm) - 2px); background: transparent; color: var(--color-text-secondary); font-size: 13px; cursor: pointer; transition: all 0.12s ease; white-space: nowrap; }
  .channel-tab:hover { color: var(--color-text); }
  .channel-tab.on { background: var(--color-surface); color: var(--color-primary-strong); font-weight: 600; box-shadow: 0 1px 3px rgb(0 0 0 / 0.08); }

  .proj-chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .proj-chip { font-size: 12px; font-family: var(--font-mono); padding: 4px 10px; border-radius: 999px; border: 1px solid var(--color-border-weak); background: var(--color-surface); color: var(--color-text-secondary); cursor: pointer; transition: all 0.12s ease; }
  .proj-chip:hover { border-color: var(--color-primary); }
  .proj-chip.on { background: color-mix(in srgb, var(--color-primary) 12%, transparent); border-color: var(--color-primary); color: var(--color-primary-strong); font-weight: 600; }

  /* 编辑弹窗：只读目标 + 行内 checkbox */
  .edit-target { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .edit-url { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); word-break: break-all; }
  /* checkbox 全站统一写法（同项目设置流转规则 .switch-row）：15px + accent-color primary */
  .inline-check { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--color-text); font-weight: 500; cursor: pointer; width: fit-content; }
  .inline-check input[type="checkbox"], .ev-check input[type="checkbox"] { width: 15px; height: 15px; accent-color: var(--color-primary); flex-shrink: 0; margin: 0; }

  .event-grid { display: grid; grid-template-columns: repeat(2, 1fr); gap: 6px; }
  /* 用 .event-grid 限定,压过全局 .form-stack label 的 display/gap(否则 gap 会从 8px 变 6px) */
  .event-grid .ev-check { display: grid; grid-template-columns: auto 1fr auto; gap: 8px; align-items: center; padding: 6px 10px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-sm); font-weight: 400; font-size: 13px; cursor: pointer; }
  .ev-check code { font-size: 11px; color: var(--color-text-muted); font-family: var(--font-mono); }
</style>
