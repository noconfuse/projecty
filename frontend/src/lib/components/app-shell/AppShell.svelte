<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import Icon from '$lib/components/icons/Icon.svelte';
  import SearchPalette from '$lib/components/SearchPalette.svelte';
  import BrandMark from '$lib/components/BrandMark.svelte';
  import type { IconName } from '$lib/components/icons/Icon.svelte';
  import { logout } from '$lib/api/auth';
  import { unreadCount } from '$lib/api/notifications';
  import { session } from '$lib/features/auth/session.svelte';
  import { initTheme, theme, toggleTheme } from '$lib/features/ui/theme.svelte';
  import WikiTreeNav from '$lib/features/wiki/WikiTreeNav.svelte';
  import WikiTreeActions from '$lib/features/wiki/WikiTreeActions.svelte';
  import type { MeResponse } from '$lib/api/types';

  let { children, user } = $props<{ children: import('svelte').Snippet; user: MeResponse }>();
  let loggingOut = $state(false);
  let unread = $state(0);
  // 未读徽标轮询:无中间件,进入页面拉一次,之后每 60 秒刷新(页面隐藏时跳过)。
  let unreadTimer: ReturnType<typeof setInterval> | undefined;

  async function refreshUnread() {
    if (document.hidden) return;
    try {
      unread = (await unreadCount()).data.count;
    } catch {
      /* 未登录或网络抖动时静默,不打扰主界面 */
    }
  }

  onMount(() => {
    void refreshUnread();
    unreadTimer = setInterval(() => void refreshUnread(), 60_000);
    document.addEventListener('visibilitychange', refreshUnread);
  });
  onDestroy(() => {
    if (unreadTimer) clearInterval(unreadTimer);
    document.removeEventListener('visibilitychange', refreshUnread);
  });

  onMount(initTheme);

  // 顶层入口:/wiki 下侧栏切换为知识库文档目录,其余路由显示工作台导航
  const section = $derived(page.url.pathname.startsWith('/wiki') ? 'wiki' : 'workbench');

  const demoMode = $derived(user.demo_mode === true);

  const navGroups = $derived([
    {
      title: '工作台',
      links: [
        { href: '/dashboard', label: '总览', icon: 'home' },
        { href: '/tasks', label: '任务', icon: 'tasks' },
        { href: '/projects', label: '项目', icon: 'projects' },
        { href: '/departments', label: '部门', icon: 'departments' },
        // 审计对普通成员也可见(成员视角看自己的操作),不是纯管理功能,放工作台。
        // URL 2026-10-02 从 /settings/audit-logs 迁到 /audit:它本来就不在「系统」组里,
        // 挂在 settings/ 下是名不副实。通知中心的风险告警深链(?tab=anomalies)已同步。
        { href: '/audit', label: '审计', icon: 'doc' },
        // L2 高危变更审批不占独立菜单（低频、消息驱动）：已收进通知中心「待审批」tab，
        // 旧 /approvals 路由 302 到 /notifications?tab=approvals。
      ] as { href: string; label: string; icon: IconName }[],
    },
    {
      title: '系统',
      links: [
        ...(user.system_role === 'super_admin' ? [{ href: '/users', label: '用户', icon: 'users' }] : []),
        { href: '/notifications', label: '通知与审批', icon: 'bell' },
        // 回收站(已删任务/项目的统一入口)低频、不污染工作台组导航,与「通知与审批」同属非纯设置项,放系统组。
        { href: '/recycle-bin', label: '回收站', icon: 'archive' },
        { href: '/settings/profile', label: '个人设置', icon: 'settings' },
        // API Key 始终显示 —— demo 模式也要让用户能走 MCP 集成流程
        { href: '/settings/api-keys', label: 'API Key', icon: 'key' },
        // Agent 接入引导：跳 API Key 页并带 ?guide=1，进页自动弹开接入指南弹窗。
        // 放 API Key 旁边 —— 接入 Agent 第一步就是建 Key，两件事是一条线。
        { href: '/settings/api-keys?guide=1', label: 'Agent 接入', icon: 'bot' },
        { href: '/settings/webhooks', label: 'Webhook', icon: 'bell' },
        // 系统管理(紧急切断)demo 模式下隐藏 —— 后端 demo_guard 也同时拦截了
        ...(!demoMode ? [{ href: '/settings/system', label: '系统管理', icon: 'settings' }] : []),
      ] as { href: string; label: string; icon: IconName }[],
    },
  ]);

  // 总览有两条路径:自己(/dashboard),以及 `/` —— `/` 会立刻重定向到 /dashboard,
  // 在那一瞬间把「总览」保持高亮,避免侧栏闪一下「什么都没选中」。
  const isActive = (href: string) => {
    // 只比 pathname：「Agent 接入」那条 href 带 ?guide=1，去掉查询串才匹配得上 /settings/api-keys。
    const path = href.split('?')[0];
    return path === '/dashboard'
      ? page.url.pathname === '/dashboard' || page.url.pathname === '/'
      : page.url.pathname.startsWith(path);
  };

  async function signOut() {
    if (loggingOut) return;
    loggingOut = true;
    const refreshToken = session.refreshToken;
    try { if (refreshToken) await logout(refreshToken); } catch { /* 本地清理仍然必须执行 */ }
    session.clear();
    await goto('/login');
  }
</script>

<div class="app-shell">
  <aside class="sidebar">
    <!-- logo 指 /dashboard(产品首页),不是 `/` —— `/` 只是重定向到 /dashboard 的跳板,
         而且营销落地页已经搬到 /landing,套在 AppShell 里的人点它没有任何意义。 -->
    <!-- 字标由 BrandMark 自己渲染(`name` 默认 true)—— 这里**不要**再手写 <span>朴捷</span>,
         否则又变成「两处各写各的品牌名」,正是这次要收掉的问题。 -->
    <a class="logo" href="/dashboard" aria-label="朴捷总览"><BrandMark size={24} tone="soft" /></a>
    {#if section === 'wiki'}
      <nav class="sidebar-nav" aria-label="知识库目录">
        <WikiTreeNav />
      </nav>
    {:else}
      <nav class="sidebar-nav" aria-label="主导航">
        {#each navGroups as group}
          <section>
            <div class="nav-section">{group.title}</div>
            {#each group.links as link}
              <a class="nav-item" href={link.href} class:active={isActive(link.href)} aria-current={isActive(link.href) ? 'page' : undefined}>
                <Icon name={link.icon} />
                <span>{link.label}</span>
                {#if link.href === '/notifications' && unread > 0}
                  <span class="nav-badge" aria-label={`${unread} 条未读通知`}>{unread > 9 ? '9+' : unread}</span>
                {/if}
              </a>
            {/each}
          </section>
        {/each}
      </nav>
    {/if}
    <div class="sidebar-footer">
      <a class="user-card" href="/settings/profile">
        <span class="user-avatar">{user.display_name.slice(0, 1)}</span>
        <span class="user-info"><strong>{user.display_name}</strong><small>{user.account}</small></span>
      </a>
      <button class="btn btn-muted logout-button" type="button" onclick={signOut} disabled={loggingOut}>
        <Icon name="logout" />{loggingOut ? '退出中…' : '退出登录'}
      </button>
    </div>
  </aside>
  <main class="content-shell">
    <div class="topbar">
      <div class="topbar-left">
        <a class="section-link" class:active={section === 'workbench'} href="/dashboard" aria-current={section === 'workbench' ? 'page' : undefined}>
          <Icon name="home" size={15} />工作台
        </a>
        <span class="topbar-sep" aria-hidden="true"></span>
        <a class="section-link" class:active={section === 'wiki'} href="/wiki" aria-current={section === 'wiki' ? 'page' : undefined}>
          <Icon name="book" size={15} />知识库
        </a>
      </div>
      <div class="topbar-actions">
        <button class="btn btn-muted search-trigger" type="button" onclick={() => window.dispatchEvent(new CustomEvent('search-palette:open'))} aria-label="搜索 (Cmd+K)">
          <Icon name="search" size={15} />
          <span>搜索</span>
          <kbd>⌘K</kbd>
        </button>
        <button class="btn btn-muted" type="button" onclick={toggleTheme} aria-label={theme.current === 'dark' ? '切换到浅色主题' : '切换到暗色主题'} title={theme.current === 'dark' ? '切换到浅色主题' : '切换到暗色主题'}>
          <Icon name={theme.current === 'dark' ? 'sun' : 'moon'} size={15} />
        </button>
      </div>
    </div>
    {#if demoMode}
      <div class="demo-banner" role="status">
        <span>Demo 模式 · 数据每小时自动重置</span>
      </div>
    {/if}
    <div class="content-scroll">{@render children()}</div>
  </main>
</div>

<SearchPalette />

<!-- 知识库侧栏的 ＋/📁/✎/🗑 只派发事件,弹窗与请求收口在 WikiTreeActions(见该文件注释)。
     挂在这一层而不是侧栏内部:侧栏是 overflow-y:auto 的滚动容器,弹窗不该跟着滚;
     而且只有 /wiki* 需要它,用 section 门控一次就够。 -->
{#if section === 'wiki'}
  <WikiTreeActions />
{/if}

<style>
  .app-shell { display: flex; min-height: 100vh; }

  /* min-width: 0 必须:否则 flex item 的自动最小尺寸 = 内容 min-content,
     知识库目录的长文本会把侧栏撑过 --sidebar-width(2026-10-18 实测)。 */
  .sidebar { position: sticky; top: 0; display: flex; flex: 0 0 var(--sidebar-width); min-width: 0; flex-direction: column; height: 100vh; background: var(--color-surface-sunken); border-right: 1px solid var(--color-border); }
  .logo { display: flex; align-items: center; gap: 8px; height: 48px; padding: 0 16px; border-bottom: 1px solid var(--color-border); font-size: 14px; font-weight: 600; letter-spacing: -0.01em; color: var(--color-text); }

  .topbar-left { display: flex; align-items: center; gap: 12px; min-width: 0; }
  .topbar-sep { flex: none; width: 1px; height: 16px; background: var(--color-border); }
  .section-link { display: flex; align-items: center; gap: 6px; padding: 6px 10px; border-radius: var(--radius-md); color: var(--color-text-secondary); font-size: 13px; transition: background-color var(--transition-fast), color var(--transition-fast); }
  .section-link:hover { color: var(--color-text); background: var(--color-hover); }
  .section-link.active { color: var(--color-text); background: var(--color-hover); font-weight: 600; }
  .section-link :global(svg) { flex: none; color: var(--color-text-muted); }
  .section-link:hover :global(svg), .section-link.active :global(svg) { color: currentColor; }

  .sidebar-nav { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; padding: 0 8px; }
  .nav-section { margin: 12px 0 6px 8px; color: var(--color-text-muted); font-size: 11px; letter-spacing: 0.06em; }
  .nav-item { display: flex; align-items: center; gap: 8px; margin-bottom: 1px; padding: 6px 8px; border-radius: var(--radius-md); color: var(--color-text-secondary); font-size: 13px; transition: background-color var(--transition-fast), color var(--transition-fast); }
  .nav-item:hover { color: var(--color-text); background: var(--color-hover); }
  .nav-item.active { color: var(--color-text); background: var(--color-hover); }
  .nav-item :global(svg) { flex: none; color: var(--color-text-muted); }
  .nav-badge { display: inline-grid; place-items: center; min-width: 18px; height: 18px; margin-left: auto; padding: 0 5px; border-radius: 999px; background: var(--color-primary); color: var(--color-on-primary); font-size: 11px; font-weight: 600; line-height: 1; }
  .nav-item:hover :global(svg), .nav-item.active :global(svg) { color: currentColor; }

  .sidebar-footer { display: grid; gap: 4px; margin-top: auto; padding: 12px 8px; border-top: 1px solid var(--color-border-weak); }
  .user-card { display: flex; align-items: center; gap: 10px; padding: 8px; border-radius: var(--radius-md); transition: background-color var(--transition-fast); }
  .user-card:hover { background: var(--color-hover); }
  .user-avatar { display: inline-grid; place-items: center; width: 28px; height: 28px; flex: none; border-radius: 50%; border: 1px solid var(--color-border); background: var(--color-hover); color: var(--color-text-secondary); font-size: 12px; font-weight: 500; }
  .user-info { display: grid; min-width: 0; }
  .user-info strong { font-size: 13px; font-weight: 500; }
  .user-info strong, .user-info small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .user-info small { color: var(--color-text-muted); font-size: 11px; }
  .logout-button { justify-content: flex-start; width: 100%; }

  .content-shell { min-width: 0; flex: 1; display: flex; flex-direction: column; }
  .topbar { position: sticky; top: 0; z-index: 5; display: flex; align-items: center; justify-content: space-between; gap: 16px; height: 48px; padding: 0 20px; background: color-mix(in srgb, var(--color-bg) 86%, transparent); backdrop-filter: blur(12px); border-bottom: 1px solid var(--color-border); }
  .topbar span { color: var(--color-text-muted); font-size: 12px; }
  .topbar-actions { display: flex; align-items: center; gap: 8px; }
  .search-trigger { display: inline-flex; align-items: center; gap: 6px; padding: 4px 10px; font-size: 13px; color: var(--color-text-muted); border: 1px solid var(--color-border); border-radius: var(--radius-md); background: transparent; cursor: pointer; transition: background-color var(--transition-fast), color var(--transition-fast); }
  .search-trigger:hover { color: var(--color-text); background: var(--color-hover); }
  .search-trigger kbd { font-family: var(--font-mono); font-size: 11px; padding: 1px 5px; border-radius: 3px; border: 1px solid var(--color-border); background: var(--color-surface-sunken); color: var(--color-text-muted); }

  .content-scroll { width: min(100%, 1440px); margin: 0 auto; padding: 16px 20px 32px; }

  .demo-banner {
    display: flex; align-items: center; justify-content: center; gap: 6px;
    padding: 6px 16px;
    font-size: 12px; font-weight: 500;
    background: var(--color-warning-bg, rgba(234, 179, 8, 0.12));
    color: var(--color-warning, #ca8a04);
    border-bottom: 1px solid var(--color-border);
  }

  @media (max-width: 1024px) {
    .sidebar { flex-basis: 64px; }
    .logo { justify-content: center; }
    /* 窄屏侧栏收成 64px 图标栏:只留标记、藏掉字标。
       ⚠️ 字标在 `BrandMark` 组件**内部**(`.brand-mark > .text`),Svelte 的作用域剪枝看不见它 ——
          写 `.logo span:last-child` 会被判成「未使用的选择器」直接剪掉;更糟的是它在浏览器里
          会匹配到 `.brand-mark` 本身,把整个 logo 一起藏了。所以必须 `:global()`。 */
    .logo :global(.text), .nav-item > span:not(.nav-badge), .nav-section, .user-info, .logout-button { display: none; }
    /* 图标栏:图标和未读徽标叠在**同一格**,徽标挂在图标右上角。
       原来是 flex + justify-content:center,而徽标带 margin-left:auto —— auto 外边距吃掉全部余量,
       图标被顶到条目左缘、数字被顶到右缘,一条 48px 宽的横排,和上下整列居中的纯图标不成一条竖线
       (2026-10-25 用户报)。改成一列 16px 的网格后,图标位置和原来完全一致,徽标只是压到它的角上。 */
    .nav-item { display: grid; grid-template-columns: 16px; justify-content: center; }
    .nav-item :global(svg), .nav-badge { grid-area: 1 / 1; }
    .nav-badge { margin-left: 0; min-width: 13px; height: 13px; padding: 0 3px; font-size: 9px; justify-self: end; align-self: start; transform: translate(70%, -45%); }
    .logout-button { display: none; }
    .user-card { justify-content: center; }
  }
  @media (max-width: 768px) {
    .app-shell { display: block; }
    .sidebar { position: static; flex-direction: row; align-items: center; width: 100%; height: auto; overflow-x: auto; border-right: 0; border-bottom: 1px solid var(--color-border); }
    .sidebar-nav { display: flex; flex-direction: row; gap: 4px; overflow-y: visible; }
    .sidebar-nav section { display: contents; }
    .nav-section { display: none; }
    .sidebar-footer { display: none; }
    .topbar { padding-inline: 16px; }
    .content-scroll { padding: 18px 16px 36px; }
  }
</style>
