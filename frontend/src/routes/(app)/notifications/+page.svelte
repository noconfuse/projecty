<script lang="ts">
  import { goto } from '$app/navigation';
  import { page as pageState } from '$app/state'; // 不叫 page：下方分页 state 已占用该名
  import { onMount } from 'svelte';
  import { ApiClientError } from '$lib/api/client';
  import { listNotifications, markAllNotificationsRead, markNotificationRead } from '$lib/api/notifications';
  import { getMyNotificationSettings } from '$lib/api/email';
  import type { Notification } from '$lib/api/types';
  import { toast } from '$lib/features/ui/toast.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Icon, { type IconName } from '$lib/components/icons/Icon.svelte';
  import PendingChangesPanel, { type ApprovalFilter } from '$lib/components/PendingChangesPanel.svelte';

  type Filter = 'all' | 'unread';
  // 页面级 tab：消息流 | 待审批队列（L2 高危变更）。审批单本质是「可操作的通知」，
  // 独立菜单入口已下线（低频、消息驱动），?tab=approvals 深链与旧 /approvals 路由都落到这里。
  type Tab = 'notifications' | 'approvals';

  let activeTab = $state<Tab>('notifications');
  let messagesLoaded = $state(false); // 从审批 tab 落地再切回消息流时才需要补拉
  let filter = $state<Filter>('all');
  let approvalFilter = $state<ApprovalFilter>('pending'); // 审批队列过滤，渲染在页头 meta 行
  let items = $state<Notification[]>([]);
  let page = $state(1);
  let total = $state(0);
  let hasMore = $state(false);
  let unread = $state(0);
  let loading = $state(true);
  let appending = $state(false);
  let markingAll = $state(false);
  let openingId = $state<string | null>(null);

  // —— 邮件通知引导（docs/19：邮件 = 站内通知外发，范围一致） ——
  // 未开启邮件通知时显示顶部引导横幅；点击「去开启」**真实跳转**到对应界面：
  //   SMTP 未配置 → /settings/system?tab=email  进入邮件服务 tab，右下角浮层提示如何配置
  //   SMTP 已配置 → /settings/profile?tab=email-notify  引导绑定邮箱 + 打开开关（镂空遮罩）
  let emailNotifyEnabled = $state(true); // 默认 true，避免尚未加载时横幅闪现
  let smtpConfigured = $state(false);

  const showEmailBanner = $derived(!emailNotifyEnabled);

  async function loadEmailSettings() {
    try {
      const s = (await getMyNotificationSettings()).data;
      emailNotifyEnabled = s.email_notify_enabled;
      smtpConfigured = s.smtp_configured;
    } catch { /* 读不到偏好就保持默认横幅不打断 */ }
  }

  function openGuide() {
    if (smtpConfigured) void goto('/settings/profile?tab=email-notify');
    else void goto('/settings/system?tab=email'); // 进入邮件服务 tab，未配置时右下角浮层提示
  }

  const typeMeta: Record<string, { icon: IconName; label: string }> = {
    // `created` 目前**不会**产生站内通知（`create` 传空收件人，只发 webhook），列在这里是为了
    //    三处 kind 完全对齐 —— 万一将来让它发通知，不至于静默降级成通用图标。
    created: { icon: 'plus', label: '新建' },
    mentioned: { icon: 'at', label: '提及' },
    assigned: { icon: 'users', label: '分配' },
    review_requested: { icon: 'check', label: '评审' },
    commented: { icon: 'comment', label: '评论' },
    status_changed: { icon: 'swap', label: '流转' },
    risk_alert: { icon: 'alert', label: '风险告警' },
    doc_changed: { icon: 'doc', label: '文档变更' },
    annotated: { icon: 'pencil', label: '批注' },
    unblocked: { icon: 'play', label: '可开工' },
    reblocked: { icon: 'undo', label: '前置回退' },
    parent_ready: { icon: 'tasks', label: '子任务完成' },
    updated: { icon: 'history', label: '更新' },
    deferred: { icon: 'clock', label: '顺延' },
    restored: { icon: 'rotate-ccw', label: '恢复' },
    deleted: { icon: 'trash', label: '删除' },
    project_added: { icon: 'folder', label: '加入项目' },
    period_started: { icon: 'play', label: '周期开启' },
    period_closed: { icon: 'square', label: '周期关闭' },
    period_close_suggested: { icon: 'flag', label: '建议关闭周期' },
    milestone_reached: { icon: 'flag', label: '里程碑达成' },
    milestone_due: { icon: 'clock', label: '里程碑到期' },
    change_approval_requested: { icon: 'pause', label: '待审批' },
    change_approved: { icon: 'check', label: '审批通过' },
    change_rejected: { icon: 'x', label: '审批拒绝' }
  };
  const metaOf = (type: string) => typeMeta[type] ?? { icon: 'bell', label: '通知' };

  // 风险告警等级：通知条目副标题的等级徽标（risk_level 由告警扫描器快照进通知行）
  const LEVEL_META: Record<string, { label: string }> = {
    critical: { label: '严重' },
    high: { label: '高' },
    medium: { label: '中' },
    low: { label: '低' },
  };
  const levelLabel = (lv: string) => LEVEL_META[lv]?.label ?? lv;

  const timeLabel = (value: string) => {
    const diff = Date.now() - new Date(value).getTime();
    const minutes = Math.floor(diff / 60_000);
    if (minutes < 1) return '刚刚';
    if (minutes < 60) return `${minutes} 分钟前`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return `${hours} 小时前`;
    if (hours < 48) return `昨天 ${new Date(value).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })}`;
    const days = Math.floor(hours / 24);
    if (days < 30) return `${days} 天前`;
    return new Date(value).toLocaleDateString('zh-CN');
  };

  // 摘要是整句文案,展示层再拆两级:首个词为操作人(加粗),任务编号片段用等宽字体。
  // risk_alert 可能无任务归属(task_key 为 null),此时不拆编号片段。
  function summaryParts(item: Notification) {
    const actorEnd = item.summary.indexOf(' ');
    const actor = actorEnd > 0 ? item.summary.slice(0, actorEnd) : '';
    const rest = actor ? item.summary.slice(actorEnd + 1) : item.summary;
    const segments = item.task_key ? rest.split(item.task_key) : [rest];
    return { actor, segments };
  }

  const visible = $derived(filter === 'unread' ? items.filter((item) => !item.read_at) : items);

  async function load(targetPage = 1, append = false) {
    if (append) appending = true;
    else {
      loading = true;
    }
    try {
      const response = await listNotifications(targetPage);
      items = append ? [...items, ...response.data.items] : response.data.items;
      page = response.data.page;
      total = response.data.total;
      hasMore = response.data.page * response.data.page_size < response.data.total;
      unread = response.data.unread_count;
      messagesLoaded = true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '通知加载失败');
    } finally {
      loading = false;
      appending = false;
    }
  }

  // 与审计页同一套约定：切 tab 只切视图，消息流按需补拉（审批 tab 落地时不浪费通知请求）
  function switchTab(tab: Tab) {
    activeTab = tab;
    if (tab === 'notifications' && !messagesLoaded) void load(1);
  }

  async function markAll() {
    markingAll = true;
    try {
      await markAllNotificationsRead();
      items = items.map((item) => ({ ...item, read_at: item.read_at ?? new Date().toISOString() }));
      unread = 0;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '操作失败');
    } finally {
      markingAll = false;
    }
  }

  // 点通知:先标记已读再跳转,失败不影响跳转。
  // ⚠️ 风险告警（risk_alert）分两个系列：H 系列（静态风险标记，打在单条日志上）有 log_id，
  //    跳审计列表并打开该日志详情；A 系列（时序聚合异常）无 log_id，跳异常事件 tab，
  //    带 task_key 时用 ?focus=<task_key> 聚焦相关异常行。
  async function open(item: Notification) {
    openingId = item.id;
    try {
      if (!item.read_at) await markNotificationRead(item.id);
    } catch {
      /* 已读标记失败不阻塞跳转 */
    } finally {
      openingId = null;
      if (item.type === 'risk_alert') {
        if (item.log_id) {
          // H 系列静态风险告警：载体是单条操作日志 → 落审计列表并打开该日志详情
          void goto(`/audit?log=${item.log_id}`);
        } else {
          // A 系列时序聚合告警：载体是异常事件 → 进异常事件 tab，带 task_key 时聚焦相关行
          const focus = item.task_key ? `&focus=${encodeURIComponent(item.task_key)}` : '';
          void goto(`/audit?tab=anomalies${focus}`);
        }
      } else if (item.type === 'change_approval_requested') {
        // L2 待审批：切到本页「待审批」tab 就地处理，而不是去任务详情（那里没有审批入口）。
        // change_approved/change_rejected 有 task_key，走下面的默认分支去任务详情即可。
        switchTab('approvals');
      } else if ((item.type === 'doc_changed' || item.type === 'mentioned' || item.type === 'annotated') && item.wiki_id) {
        // 文档类通知深链到**文档页**：它们的 task_key 恒为 null（`doc_changed` 的接收人来自
        // 多条关联任务；`mentioned` 是正文里 @人，见 docs/15 §9.7；`annotated` 是批注行作者），
        // 不加这一支会落进下面的兜底分支跳到异常 tab，用户点进去会一脸问号。
        // ⚠️ 必须带 `&& item.wiki_id` 这个条件：**任务评论**里的 @ 也是 `mentioned`，
        //    但它有 task_key、wiki_id 为 null，要走下面的任务分支。
        void goto(`/wiki/${item.wiki_id}`);
      } else if ((item.type === 'period_started' || item.type === 'period_closed') && item.project_key) {
        // 周期类通知没有 task_key（深链靠 project_key）⇒ 必须在这里拦下，
        // 否则会落进下面的兜底分支跳到异常 tab，用户点进去一脸问号。
        void goto(`/projects/${item.project_key}/periods`);
      } else if ((item.type === 'milestone_reached' || item.type === 'milestone_due') && item.project_key) {
        void goto(`/projects/${item.project_key}/milestones`);
      } else if (item.type === 'project_added' && item.project_key) {
        // 「被加入项目」没有 task_key / wiki_id，深链只有 project_key ⇒ 必须在这里拦下，
        // 否则会落进下面的兜底分支跳到异常 tab。
        void goto(`/projects/${item.project_key}`);
      } else if (item.type === 'deleted' && item.project_key) {
        // 任务已删 ⇒ `/tasks/<key>` 会 404（任务详情不含已删任务）。
        // 跳独立回收站：任务 tab 按可见项目过滤，可以就地恢复（项目内任务回收站弹窗也仍在）。
        void goto('/recycle-bin');
      } else if (item.task_key) {
        void goto(`/tasks/${item.task_key}`);
      } else {
        void goto('/audit?tab=anomalies');
      }
    }
  }

  onMount(() => {
    // 深链：?tab=approvals 直接落到待审批队列（旧 /approvals 路由也重定向到这里）
    if (pageState.url.searchParams.get('tab') === 'approvals') activeTab = 'approvals';
    if (activeTab === 'notifications') void load(1);
    void loadEmailSettings();
  });
</script>

{#if showEmailBanner}
  <div class="email-banner">
    <Icon name="bell" size={14} />
    <span class="email-banner-text">
      <strong>开启邮件通知</strong>
      <span>站内通知同步发邮件到你的邮箱，未登录系统也不错过提醒。</span>
    </span>
    <button type="button" class="email-banner-cta" onclick={openGuide}>去开启</button>
  </div>
{/if}

<PageHeader title="通知与审批" description={activeTab === 'approvals' ? '待你审批的高危变更' : unread > 0 ? `${unread} 条未读 · 共 ${total} 条` : `共 ${total} 条`}>
  {#snippet meta()}
    <!-- 两个页面级 tab 都在 meta 行渲染自己的过滤器（segmented = 过滤当前列表），
         保证页头高度恒定、标题行 tab 位置不跳动；「全部标为已读」是消息列表的批量操作，
         属列表级，也放这一行（btn-sm 32px ≈ segmented 30px，居中无感知），右端对齐 -->
    {#if activeTab === 'notifications'}
      <div class="segmented" role="tablist" aria-label="通知过滤">
        <button class:active={filter === 'all'} role="tab" aria-selected={filter === 'all'} type="button" onclick={() => (filter = 'all')}>全部</button>
        <button class:active={filter === 'unread'} role="tab" aria-selected={filter === 'unread'} type="button" onclick={() => (filter = 'unread')}>未读 {unread}</button>
      </div>
      <button class="btn btn-secondary btn-sm mark-all" type="button" onclick={markAll} disabled={markingAll || !unread}>
        {markingAll ? '处理中…' : '全部标为已读'}
      </button>
    {:else}
      <div class="segmented" role="tablist" aria-label="审批单过滤">
        <button class:active={approvalFilter === 'pending'} role="tab" aria-selected={approvalFilter === 'pending'} type="button" onclick={() => (approvalFilter = 'pending')}>待审批</button>
        <button class:active={approvalFilter === 'all'} role="tab" aria-selected={approvalFilter === 'all'} type="button" onclick={() => (approvalFilter = 'all')}>全部</button>
      </div>
    {/if}
  {/snippet}
  {#snippet titleActions()}
    <!-- 页面级 tab 钉在 **标题同一行** 的最右侧（下划线样式，与 meta 行 segmented 过滤器区分层级：
         tab = 切页面内容，segmented = 过滤当前列表）；这里只放页面级控件，列表级操作
         （如「全部标为已读」）一律去 meta 行 -->
    <div class="page-tabs" role="tablist" aria-label="通知视图切换">
      <button class:active={activeTab === 'notifications'} role="tab" aria-selected={activeTab === 'notifications'} type="button" onclick={() => switchTab('notifications')}>消息</button>
      <button class:active={activeTab === 'approvals'} role="tab" aria-selected={activeTab === 'approvals'} type="button" onclick={() => switchTab('approvals')}>待审批</button>
    </div>
  {/snippet}
</PageHeader>

{#if activeTab === 'approvals'}
  <PendingChangesPanel bind:filter={approvalFilter} />
{:else if loading}
  <LoadingState label="正在加载通知…" />
{:else if !visible.length}
  <EmptyState title={filter === 'unread' ? '没有未读通知' : '暂无通知'} icon="bell" />
{:else}
  <section class="panel">
    {#each visible as item (item.id)}
      {@const parts = summaryParts(item)}
      {@const meta = metaOf(item.type)}
      <button class="notification-row" class:unread={!item.read_at} type="button" disabled={openingId === item.id} onclick={() => open(item)}>
        <span class="glyph g-{item.type}" aria-hidden="true"><Icon name={meta.icon} size={14} /></span>
        <span class="content">
          <span class="head-line">
            {#if parts.actor}<strong>{parts.actor}</strong>{/if}
            {#each parts.segments as segment, index}
              {segment}{#if index < parts.segments.length - 1}<code>{item.task_key}</code>{/if}
            {/each}
            <time>{timeLabel(item.created_at)}</time>
          </span>
          <span class="type-line">
            {meta.label}{#if item.type === 'risk_alert' && item.risk_level}<span class="lv lv-{item.risk_level}">{levelLabel(item.risk_level)}</span>{/if} · {item.project_key ?? '平台'}
          </span>
        </span>
      </button>
    {/each}
  </section>
  {#if hasMore}
    <div class="pager center">
      <button class="btn btn-secondary btn-sm" type="button" disabled={appending} onclick={() => void load(page + 1, true)}>
        {appending ? '加载中…' : '加载更多'}
      </button>
    </div>
  {/if}
{/if}

<style>
  /* .page-head / .meta-row / .sep / .pager 已统一在 components.css */

  /* 「全部 / 未读」的分段切换已挪到页头 meta 行;原来那层只含单个子元素的 .toolbar 已删除。
     .segmented 已统一在 components.css */
  .mark-all { margin-left: auto; } /* meta 行内推到右端:列表级操作,与左侧过滤器分开 */

  /* 页面级 tab（标题栏右侧）：下划线样式，刻意区别于 meta 行的 .segmented 过滤器 ——
     tab 切的是页面内容（消息流/审批队列），segmented 过滤的是当前列表，两者不是一个层级 */
  .page-tabs { display: flex; align-items: center; gap: 2px; }
  .page-tabs button {
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    padding: 6px 10px;
    font-size: 13px;
    color: var(--color-text-muted);
    cursor: pointer;
    transition: color var(--transition-fast), border-color var(--transition-fast);
  }
  .page-tabs button:hover { color: var(--color-text); }
  .page-tabs button.active { color: var(--color-primary-strong); border-bottom-color: var(--color-primary); font-weight: 500; }

  /* 邮件通知引导横幅:整页最顶部、PageHeader 上方,与授权提示横幅同款矮条 */
  .email-banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 16px;
    margin-bottom: 12px;
    font-size: 12.5px;
    border: 1px solid color-mix(in srgb, var(--color-primary) 22%, transparent);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--color-primary) 10%, var(--color-surface));
    color: var(--color-text-secondary);
  }
  .email-banner :global(svg) { flex: none; color: var(--color-primary-strong); }
  .email-banner-text { min-width: 0; display: flex; align-items: baseline; gap: 8px; }
  .email-banner-text strong { flex: none; color: var(--color-text); font-weight: 500; white-space: nowrap; }
  .email-banner-text span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .email-banner-cta {
    margin-left: auto; flex: none;
    border: 0; background: transparent; padding: 0;
    color: var(--color-primary-strong); font-size: 12.5px; font-weight: 500;
    cursor: pointer; white-space: nowrap;
  }
  .email-banner-cta:hover { text-decoration: underline; }

  .panel { background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); overflow: hidden; }
  .notification-row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    width: 100%;
    padding: 12px 14px;
    border: 0;
    border-top: 1px solid var(--color-border-weak);
    border-left: 2px solid transparent;
    background: transparent;
    color: var(--color-text);
    font-size: 13px;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--transition-fast);
  }
  .notification-row:first-child { border-top: 0; }
  .notification-row:hover { background: var(--color-hover); }
  .notification-row.unread { background: color-mix(in srgb, var(--color-primary) 6%, transparent); border-left-color: var(--color-primary); }
  .notification-row.unread:hover { background: color-mix(in srgb, var(--color-primary) 10%, transparent); }
  .notification-row:disabled { cursor: wait; }
  .glyph {
    flex: none;
    width: 26px;
    height: 26px;
    border-radius: 50%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: var(--color-hover);
    color: var(--color-text-muted);
    font-size: 12px;
  }
  .g-mentioned { background: color-mix(in srgb, var(--color-primary) 14%, transparent); color: var(--color-primary); font-weight: 600; }
  .g-review_requested { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .g-commented { background: color-mix(in srgb, #0f766e 14%, transparent); color: #0f766e; }
  .g-status_changed { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .g-assigned { background: color-mix(in srgb, #9333ea 12%, transparent); color: #9333ea; }
  .g-risk_alert { background: color-mix(in srgb, var(--color-danger) 14%, transparent); }

  .content { flex: 1; min-width: 0; }
  .head-line { display: flex; align-items: baseline; gap: 6px; min-width: 0; flex-wrap: wrap; }
  .head-line strong { font-weight: 500; flex: none; }
  .head-line code { font-family: var(--font-mono); font-size: 12px; color: var(--color-primary-strong); }
  .notification-row time { margin-left: auto; font-size: 12px; color: var(--color-text-muted); white-space: nowrap; flex: none; }
  .type-line { display: block; margin-top: 2px; color: var(--color-text-muted); font-size: 12px; }

  /* 风险等级徽标（risk_alert 副标题）：critical 深红、high 红、medium 橙、low 灰 */
  .lv {
    display: inline-block; margin: 0 4px; padding: 0 6px;
    border-radius: var(--radius-sm); font-size: 11px; line-height: 16px;
    vertical-align: 1px;
  }
  .lv-critical { background: var(--color-danger); color: #fff; }
  .lv-high { background: color-mix(in srgb, var(--color-danger) 16%, transparent); color: var(--color-danger); }
  .lv-medium { background: color-mix(in srgb, var(--color-warning) 18%, transparent); color: var(--color-warning); }
  .lv-low { background: var(--color-surface-sunken); color: var(--color-text-muted); }

  @media (max-width: 640px) {
    .notification-row time { margin-left: 0; width: 100%; }
  }
</style>
