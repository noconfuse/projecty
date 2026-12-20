# 07 - 前端 SvelteKit 与视觉设计

> **文档状态**：Draft 0.4  
> **上级文档**：[00-项目管理服务设计文档索引](./00-项目管理服务设计文档.md)

---

## 1. 前端形态

Projecty 不是单页 Demo，而是复杂多页面 Web 应用。推荐使用 SvelteKit 文件路由、嵌套路由布局、页面级数据加载和表单提交。

---

## 2. 路由树

> **2026-10-02 整段重写。** 旧版这一节把 `(auth)/forgot-password/`、`(app)/search/+page.svelte`、
> `settings/account/+page.svelte`、`(app)/+layout.server.ts`、`api/` 都写成了真实路由 —— 它们
> **一个都不存在**（`search/`、`projects/new/` 是从来没放过文件的空目录，2026-10-02 已删）。
> 拿它当设计评审底稿之前，请以 `find frontend/src/routes -type f` 的实际输出为准。

```text
src/routes/
├── +layout.ts                        # ssr = false / prerender = false（纯 SPA，无服务端）
├── +layout.svelte                    # 只挂全局样式，不判登录
├── +page.svelte                      # ★ 跳板：goto('/dashboard', { replaceState: true })
├── landing/+page.svelte              # ★ 营销落地页（不在 (app) 组里，不套 AppShell）
├── (auth)/
│   └── login/+page.svelte            # 登录；读 ?redirect= 回跳到「登录前那一页」
└── (app)/                             # ★ 全仓唯一的登录门槛在这一层的 +layout.svelte
    ├── +layout.svelte                # 无 token → /login?redirect=<当前路径>
    ├── dashboard/+page.svelte        # 总览（产品首页）
    ├── tasks/
    │   ├── +page.svelte              # 任务列表（跨项目）
    │   └── [taskKey]/+page.svelte    # 任务详情
    ├── projects/
    │   ├── +page.svelte              # 项目目录，可按部门/负责人筛选
    │   └── [projectKey]/
    │       ├── +layout.svelte        # 项目上下文导航与项目工具栏
    │       ├── +page.svelte          # 项目概览
    │       ├── tasks/+page.svelte    # 任务视图（看板/列表/时间线/日历在同一页切换）
    │       ├── board/                # 只留 +page.ts：redirect(307, …/tasks?…)
    │       ├── list/                 # 同上
    │       ├── subtasks/             # 同上（父任务-子任务分解）
    │       ├── milestones/+page.svelte
    │       ├── periods/+page.svelte
    │       ├── work-logs/+page.svelte
    │       ├── members/+page.svelte  # 直接成员 + 部门授权
    │       ├── wiki/+page.svelte
    │       ├── logs/+page.svelte     # 项目操作日志
    │       └── settings/+page.svelte
    ├── departments/
    │   ├── +page.svelte              # 部门目录；父部门可见下级部门
    │   └── [departmentId]/+page.svelte   # 部门项目和成员概览
    ├── wiki/
    │   ├── +page.svelte              # 知识库首页
    │   └── [wikiId]/+page.svelte     # 文档编辑
    ├── audit/+page.svelte            # 审计（列表 / 异常事件 / 最近 Agent 活动）
    ├── notifications/+page.svelte
    ├── users/+page.svelte            # 超级管理员可见
    └── settings/
        ├── profile/+page.svelte
        ├── api-keys/+page.svelte
        ├── webhooks/+page.svelte
        └── system/+page.svelte       # 超级管理员可见
```

**三个入口各是什么，别搞混：**

| 路径 | 是什么 | 谁去 |
|---|---|---|
| `/` | **跳板**，不是页面。`onMount` 里 `goto('/dashboard', { replaceState: true })` | 所有人（未登录会被 `/dashboard` 那道门槛弹去登录页，登录后自动送回） |
| `/landing` | **营销页**。讲「朴捷是什么」，不碰业务数据、不套 AppShell | 从外部点进来的人 |
| `/dashboard` | **产品首页（总览）** | 登录后 |

**几条容易写错的：**

- **没有 `+layout.server.ts` / `+page.server.ts` / `api/`。** 纯 SPA（`adapter-static` + `fallback: 'index.html'`），
  静态产物由后端 axum `ServeDir` 托管；所有数据走 `lib/api/*` 直接打 Rust 后端，不经 SvelteKit BFF。
- **`board/` `list/` `subtasks/` 里没有 `+page.svelte`**，只有一个 `+page.ts` 做
  `redirect(307, '/projects/<key>/tasks?…')`。真正的视图是 `tasks/` 下的组件
  （`BoardView` / `ListView` / `TimelineView` / `CalendarView` / `TaskStats` …）。
- **时间线和日历不是独立路由**，是 `tasks/` 页里的视图切换。
- **`/` 的重定向必须用 `goto(…, { replaceState: true })`**，不能用 `+page.ts` 里的 `throw redirect()`
  —— 后者是 push 导航，会在历史栈里留下 `/` 那一格，用户按返回键会被弹回来。

---

## 3. 组件边界

> **2026-10-02 整段重写。** 旧版列的 `components/navigation/`、`components/project/`、
> `components/task/`、`components/milestone/`、`components/operation-log/`、`components/ui/`
> **六个全都不存在**；`features/` 那份也漏了 4 个、多了 2 个。

```text
src/lib/
├── api/                    # 按资源分文件：client.ts（fetch 封装 + 错误类型）
│                           #   + auth / projects / tasks / wikis / audit / notifications /
│                           #     webhooks / custom_fields / milestones / periods /
│                           #     work_logs / attachments / collab / search / stats / users …
├── components/
│   ├── app-shell/AppShell.svelte     # 侧栏 + 顶栏 + 通知入口
│   ├── icons/Icon.svelte
│   ├── audit/                        # AgentTraces / AuditDetailModal / RiskBadge
│   ├── rules/                        # TransitionRuleEditor
│   └── *.svelte                      # 25 个散装通用件：Modal / ModalSheet / Dropdown /
│                                     #   ActionMenu / Avatar / StatusBadge / PriorityPill /
│                                     #   DatePicker / SearchPalette / AttachmentPreview /
│                                     #   WikiEditor / PageHeader / EmptyState / MetricCard …
├── features/
│   ├── auth/                         # me.svelte.ts / session.svelte.ts
│   ├── ui/                           # DialogHost / ToastHost + dialog / toast /
│   │                                 #   theme / page-refresh 四个 .svelte.ts
│   ├── wiki/                         # WikiTreeNav / WikiTreeActions / wiki-tree.svelte.ts
│   ├── board/                        # Board / BoardCard / BoardColumn
│   ├── task-list/                    # MemberPicker
│   ├── project-settings/             # UserSearchSelect
│   └── user-form/                    # DepartmentGroupSelect
├── schemas/project.ts
├── stores/ui.svelte.ts
└── styles/
    ├── tokens.css                    # 设计令牌：**暗色为默认**，[data-theme='light'] 覆盖
    ├── globals.css                   # 裸控件基线、焦点环、滚动条
    └── components.css                # 全局组件类：.btn* / .field* / .data-table / .segmented …
```

跨页面 store 只保存当前用户、当前部门筛选、导航折叠、主题和通知未读数。项目任务数据由页面
自己的加载逻辑管理，避免把所有后端数据塞进一个全局 store。

---

## 4. 视觉方向

> **⚠️ 本节已过时（2026-10-02 标注）。** 下面描述的「浅色项目工作台」是最初的参考方向，
> 但产品后来改成了 **暗色为默认主题**（见 §6），落地页则**强制暗色**、不受用户主题影响。
> 保留原文仅作决策留痕，**不要按本节的「白色侧栏 / 雾灰主背景」去写新页面**。

原文（已过时）：参考用户 HTML 中的浅色项目工作台风格：

- 白色侧栏。
- 雾灰主背景。
- 蓝色主色。
- 卡片化任务。
- 顶部操作栏。
- 任务状态、负责人、优先级可快速扫描。

仍然成立的两条：

- **不使用 Tailwind CSS**，不继续堆叠过多渐变和装饰。
- 核心记忆点放在「清晰的项目导航脊柱 + 高对比任务状态色带 + 可快速扫描的信息层级」。
- 卡片**一律不用投影**（`--shadow-sm` / `--shadow-md` 都是 `none`），投影只留给弹层。

---

## 5. 字体

**当前实现（2026-10-02，`frontend/src/lib/styles/tokens.css:76-83`）：纯系统字体栈，零外部依赖、零额外体积。**

```css
:root {
  --font-ui: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC",
             "HarmonyOS Sans SC", "MiSans", "Hiragino Sans GB",
             "Microsoft YaHei", system-ui, sans-serif;
  --font-mono: "SF Mono", "SFMono-Regular", "Cascadia Code",
               "JetBrains Mono", Menlo, monospace;
}
```

- 由平台 UI 字体领衔：macOS 走 SF Pro、Windows 走 Segoe UI，中文按序回退到苹方 /
  HarmonyOS Sans / MiSans / 微软雅黑。
- **回退是逐字符解析的** —— 拉丁和中文可以来自不同字体，这是预期行为，不是 bug。
- **不存在 `--font-display` 这个令牌。** 全仓唯一的衬线用法是 wiki 文档标题
  （`wiki/[wikiId]/+page.svelte:785`，`Georgia, 'Songti SC', 'Noto Serif SC', serif`，38px/700）。
**仍然成立的硬规则：不使用 Inter / Intel One / Roboto 作为主字体，也不依赖外部字体 CDN。**

- ⚠️ 曾经把 `Inter` 排在 `--font-ui` 第一位（2026-10-02 移除）—— 它和上面这条规则直接冲突，
  而且**只覆盖拉丁字母**：中文照样落到 PingFang SC，导致同一行里拉丁比中文重一档。
  当时机器上**根本没装 Inter**，一直静默回退，所以问题被掩盖了很久。
  （验证字体有没有真的生效**不能**用 `document.fonts.check('16px Inter')` ——
  Chrome 对任何系统字体名都返回 `true`，不校验存在性；要量文字宽度。）

**Linux 中文一致性**：如需保证，可自托管经过许可的 `Noto Sans SC` 子集 —— 目前**未做**。

---

## 6. 色彩 token

**当前实现（2026-10-04，`frontend/src/lib/styles/tokens.css`）：暗色为默认（碳面 + 琥珀主色），浅色为覆盖（奶油卡面 + 深琥珀）。**
`app.html` 首帧读 `localStorage['projecty.theme']`，只有它等于 `'light'` / `'dark'` 时才用它，
**否则一律 `dark`**。落地页（`.landing`）自己再声明一份暗色令牌，因此不受用户主题影响。

暗色（默认，`:root`）：

```css
:root {
  color-scheme: dark;
  --color-bg: #101418;
  --color-surface: #171c23;
  --color-surface-raised: #1d232b;
  --color-surface-sunken: #0b0e12;
  --color-border: #2b323c;
  --color-border-strong: #3a424e;
  --color-border-weak: #232931;
  --color-text: #ece7d8;
  --color-text-secondary: #c9c4b4;
  --color-text-muted: #91938a;
  --color-primary: #e9a13b;
  --color-primary-strong: #f2b45c;
  --color-primary-soft: rgba(233, 161, 59, .14);
  --color-on-primary: #1e2320;   /* 琥珀底上的文字色（徽章等），明暗同值 */
  --color-success: #5bb98b;
  --color-warning: #e06c4f;      /* 挪向红橙，给琥珀主色让出色相 */
  --color-danger: #eb5757;
  --color-scrim: rgba(8, 9, 10, .6);   /* 明暗共用，刻意不做两套 */
  --shadow-sm: none;
  --shadow-md: none;
  --radius-sm: 4px;
  --radius-md: 6px;
  --radius-lg: 8px;
}
```

浅色覆盖（`:root[data-theme='light']`，与暗色碳面同族的暖纸身份）——**只列被覆盖的**；
交互反馈、优先级/状态色与弹层阴影也各有浅色值，全集以 tokens.css 为准：

```css
:root[data-theme='light'] {
  color-scheme: light;
  --color-bg: #f4f0e6;
  --color-surface: #faf7ee;
  --color-surface-raised: #fdfbf4;
  --color-surface-sunken: #ece7d8;
  --color-border: #ddd6c3;
  --color-border-strong: #c7bfa9;
  --color-border-weak: #e8e3d3;
  --color-text: #1e2320;
  --color-text-secondary: #45483f;
  --color-text-muted: #6b6a5e;
  --color-primary: #b57607;
  --color-primary-strong: #8a5c06;
  --color-primary-soft: #f3e9d2;
  --color-success: #2fa36b;
  --color-warning: #bd4a2c;
  --color-danger: #d85462;
}
```

状态颜色必须同时有文字、图标或形状表达，不能只依赖颜色。

> **⚠️ 本节此前记录的是两套已废弃的色板**（最早的浅色板主色 `#4f7df3`，以及其后的
> 暗色靛蓝板 `--color-primary: #5e6ad2`、背景 `#0f1011`、浅色「Linear 风双色板」），
> 都和现在的代码**对不上**。2026-10-04 色彩身份与落地页对齐为琥珀主色 + 暖纸色系，
> 本节按实际令牌重写。
>
> **品牌标记**：全站唯一的 logo 出口是 `frontend/src/lib/components/BrandMark.svelte`
> （2026-10-02 定案：「朴」字骨架标记，solid / soft 两种色调；朴捷为主名、Projecty 为英文副名）。

---

## 7. 关键页面

### 看板页

- 列头包含状态名称、任务数、列菜单。
- 每列分批加载，避免百万任务量下拉爆接口。
- 拖拽失败恢复原位置并显示错误原因。
- 桌面端看板容器横向滚动。
- 小屏不把列压到 160px 以下。

### 列表页

- 筛选条件同步到 URL。
- 表格列：编号、标题、状态、优先级、负责人、里程碑、截止日期、更新时间。
- 第一版批量操作只开放低风险能力：批量改状态、批量改负责人、批量加标签。
- 删除不作为批量默认入口。

### 任务详情页/抽屉

1. 标题和任务编号。
2. 状态、优先级、负责人、截止日期、里程碑。
3. 描述。
4. 父任务/子任务区，只展示两层。
5. 阻塞关系与依赖关系。
6. 评论与操作日志时间线。
7. 危险操作区：删除、恢复，按权限显示。

---

## 8. 响应式断点

| 断点 | 布局行为 |
|---|---|
| `>= 1280px` | 完整侧栏、双栏详情、看板多列、列表显示完整字段 |
| `1024–1279px` | 侧栏可折叠，详情改为抽屉，列表减少次要列 |
| `768–1023px` | 侧栏默认折叠，看板保持横向滚动，工具条允许换行 |
| `< 768px` | 侧栏抽屉、顶部操作收进菜单、详情全屏、列表改为卡片化行 |
| `< 480px` | 新建/编辑表单单列，按钮使用底部固定操作栏 |

必须在 1280×800、1024×768、768×1024、390×844 四类 viewport 实际检查，不能只以 CSS 编译成功作为视觉验收。
