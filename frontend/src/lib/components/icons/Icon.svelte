<script lang="ts">
  // 内联 SVG 图标:24 网格 stroke 线条,currentColor 跟随文字色,保持零运行时依赖。
  export type IconName =
    | 'home' | 'tasks' | 'projects' | 'departments' | 'search' | 'users'
    | 'bell' | 'settings' | 'sun' | 'moon' | 'plus' | 'logout' | 'image' | 'close'
    | 'key' | 'trash' | 'download' | 'upload' | 'filter' | 'x' | 'book' | 'doc'
    | 'attach' | 'history' | 'pencil' | 'folder' | 'link' | 'eye' | 'eye-off'
    | 'chevron-left' | 'chevron-right' | 'chevron-down'
    | 'template' | 'bookmark' | 'send' | 'undo' | 'external'
    // 审计动作列用(2026-11-08):此前该列渲染 emoji,与这套线条图标两套语言,全部换掉。
    | 'comment' | 'clock' | 'tag' | 'branch' | 'copy' | 'move' | 'swap' | 'alert'
    | 'lock' | 'archive' | 'flag' | 'play' | 'stop' | 'pause' | 'bot' | 'bell-off' | 'info'
    // 保存类按钮用（2026-11-09）：流转规则「保存策略」此前是 💾 emoji，统一成线条图标。
    | 'save'
    // 个人设置「重新播放引导」用：逆时针回旋箭头（lucide rotate-ccw 同款路径）。
    | 'rotate-ccw'
    // 通知/勾选类用：独立对勾、@ 提及、实心方块（周期关闭）。
    | 'check' | 'at' | 'square';

  let { name, size = 16 }: { name: IconName; size?: number } = $props();

  const paths: Record<IconName, string> = {
    home: 'M3 10.5 12 3l9 7.5M5 9.5V21h5v-6h4v6h5V9.5',
    tasks: 'M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM8.5 12.5l2.5 2.5 4.5-4.5',
    projects: 'M4 7h16a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1ZM9 7V5a2 2 0 0 1 2-2h2a2 2 0 0 1 2 2v2M3 12h18',
    departments: 'M9.5 3h5v4h-5zM3.5 17h5v4h-5zM15.5 17h5v4h-5zM12 7v3m0 0H6.5v7M12 10h5.5v7',
    search: 'M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14ZM16.5 16.5 21 21',
    users: 'M9 4.5a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7ZM3.5 20c0-3 2.5-5 5.5-5s5.5 2 5.5 5M16 5a3 3 0 0 1 0 6M17.5 15c2 .8 3 2.5 3 5',
    bell: 'M6 9a6 6 0 1 1 12 0c0 4 1.5 5.5 1.5 5.5h-15S6 13 6 9M10 19a2 2 0 0 0 4 0',
    settings: 'M4 8h7M16 8h4M14 6v4M4 16h4M13 16h7M9 14v4',
    sun: 'M12 8a4 4 0 1 1 0 8 4 4 0 0 1 0-8ZM12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.2 5.2l1.4 1.4M17.4 17.4l1.4 1.4M18.8 5.2l-1.4 1.4M6.6 17.4l-1.4 1.4',
    moon: 'M20 14.5A8.5 8.5 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5Z',
    plus: 'M12 5v14M5 12h14',
    logout: 'M9 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h3M16 8l4 4-4 4M20 12H9',
    image: 'M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM9.5 9a1.5 1.5 0 1 1 0 .01M5 17l4.5-4.5 3 3 3-3L19 17',
    close: 'M6 6l12 12M18 6 6 18',
    key: 'M15.5 8.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0zM12 12v9M8.5 18H5v3M10 13l-3 3',
    trash: 'M4 7h16M10 11v6M14 11v6M5 7l1 13a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1l1-13M9 7V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v3',
    download: 'M12 3v12m0 0-4-4m4 4 4-4M4 21h16',
    upload: 'M12 17V5m0 0-4 4m4-4 4 4M4 21h16',
    filter: 'M3 4h18l-7 8v7l-4-2v-5L3 4z',
    x: 'M18 6 6 18M6 6l12 12',
    book: 'M4 19.5A2.5 2.5 0 0 1 6.5 17H20M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z',
    doc: 'M6 2h8l6 6v12a2 2 0 0 1-2 2H6a2 2 0 0 1 2-2V4a2 2 0 0 1 2-2zM14 2v6h6',
    // 编辑器页顶栏用:附件(回形针) / 版本历史(时钟 + 回退箭头)
    attach: 'm16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.485 8.485a6 6 0 1 0 8.485 8.485L21 12',
    history: 'M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M12 7v5l4 2',
    // 侧栏树用：目录(文件夹) / 重命名(铅笔)。24 网格 stroke 线条，与上面同一套。
    folder: 'M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z',
    pencil: 'M21.17 6.81a1 1 0 0 0-3.98-3.99L3.84 16.17a2 2 0 0 0-.5.83l-1.32 4.36a.5.5 0 0 0 .62.62l4.36-1.32a2 2 0 0 0 .83-.5zM15 5l4 4',
    // 手册「复制公开链接」用：链条(两个环扣)。与上面同一套 24 网格 stroke 线条。
    link: 'M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71',
    'chevron-left': 'M15 18l-6-6 6-6',
		'chevron-right': 'M9 18l6-6-6-6',
		'chevron-down': 'M6 9l6 6 6-6',
    // 密码显示/隐藏（系统管理 SMTP 配置用）
    eye: 'M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z',
    'eye-off': 'M3 3l18 18M10.6 5.1A10.9 10.9 0 0 1 12 5c6.5 0 10 7 10 7a17.9 17.9 0 0 1-2.2 3M6.6 6.6A17.6 17.6 0 0 0 2 12s3.5 7 10 7c1.2 0 2.3-.2 3.3-.5M9.9 9.9a3 3 0 0 0 4.2 4.2',
    // 文档模板（编辑器顶栏的下拉触发按钮用）：文档 + 内部**虚线框**（"版式占位"的意思）。
    // ⚠️ 虚线那一截不在 `paths` 里 —— 见下面 `dashPaths`。
    template: 'M6 3h8l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5',
    // 「另存为模板」菜单项用：书签。
    bookmark: 'M6 3h12v18l-6-4-6 4V3z',
    // webhook「测试推送」用：纸飞机（feather send 同款路径）。
    send: 'M22 2 11 13M22 2 15 22l-4-9-9-4 20-7z',
    // 审计「人工纠偏（撤回）」用：回退箭头（lucide undo 同款路径）。
    undo: 'M3 7v6h6M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13',
    // 「在知识库打开」（新标签跳转）用：外部链接（feather/lucide external-link 同款路径）。
    external: 'M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6M15 3h6v6M10 14L21 3',
    // ── 审计动作列 ──(feather/lucide 同款路径或同网格手绘,均为 stroke 线条)
    comment: 'M21 15a2 2 0 0 1-2 2H8l-5 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z',
    clock: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18ZM12 7v5l3 2',
    tag: 'M20.6 13.4 13.4 20.6a2 2 0 0 1-2.8 0L2 12V2h10l8.6 8.6a2 2 0 0 1 0 2.8ZM7 7h.01',
    branch: 'M6 3v12M6 15a3 3 0 1 1 0 6 3 3 0 0 1 0-6ZM18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a9 9 0 0 1-9 9',
    copy: 'M9 9h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1ZM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1',
    move: 'M5 9 2 12l3 3M9 5l3-3 3 3M15 19l-3 3-3-3M19 9l3 3-3 3M2 12h20M12 2v20',
    swap: 'M8 3 4 7l4 4M4 7h16M16 21l4-4-4-4M20 17H4',
    alert: 'M12 3 2 20h20L12 3ZM12 10v4M12 17h.01',
    lock: 'M5 11h14a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-8a1 1 0 0 1 1-1ZM8 11V7a4 4 0 0 1 8 0v4',
    archive: 'M3 4h18v5H3zM5 9v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9M10 13h4',
    flag: 'M4 15s1-1 4-1 5 2 8 2 4-1 4-1V3s-1 1-4 1-5-2-8-2-4 1-4 1zM4 22v-7',
    play: 'M7 5v14l12-7z',
    stop: 'M6 6h12v12H6z',
    pause: 'M10 5v14M14 5v14',
    bot: 'M12 2v3M5 8h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2ZM9 13h.01M15 13h.01M9 17h6',
    'bell-off': 'M6.1 6.1C6 7 6 8 6 9c0 4-1.5 5.5-1.5 5.5h11M9.4 4.6A6 6 0 0 1 18 9c0 4 1.5 5.5 1.5 5.5h-1M3 3l18 18M10 19a2 2 0 0 0 4 0',
    info: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18ZM12 11v5M12 8h.01',
    // 软盘（lucide save 同款路径，24 网格 stroke 线条）
    save: 'M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2zM17 21v-8H7v8M7 3v5h8',
    // 逆时针回旋箭头（lucide rotate-ccw 同款路径）
    'rotate-ccw': 'M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5',
    // 对勾（lucide check 同款路径）
    check: 'M20 6 9 17l-5-5',
    // @ 提及（lucide at-sign 同款路径）
    at: 'M16 12a4 4 0 1 0-7.99 1M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-3.99 7.99',
    // 实心方块（周期关闭），用 fill 而非描边
    square: 'M6 6h12v12H6z',
  };

  // ⚠️ 只有 `template` 需要虚线。Icon 组件**没有** dasharray 能力（上面全是单条 `<path d>`），
  //    所以虚线只能走这条「第二条 path」的路子。
  //    为什么不把 `paths` 的值改成 `{ d, dash }` 对象：那要动上面 30 多个图标的写法，
  //    而这里只需要给 1 个图标加虚线 —— 加一张可选的旁表，改动面最小。
  const dashPaths: Partial<Record<IconName, string>> = {
    template: 'M8 10h8v8H8z',
  };

  // 实心填充图标（默认是 stroke 线条）。与 dashPaths 同款旁表，不改动 paths 主体写法。
  const fillPaths: Partial<Record<IconName, string>> = {
    square: paths.square,
  };
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if fillPaths[name]}
    <path d={fillPaths[name]} fill="currentColor" stroke="none" />
  {:else}
    <path d={paths[name]} />
  {/if}
  {#if dashPaths[name]}
    <path d={dashPaths[name]} stroke-dasharray="2.6 2.2" />
  {/if}
</svg>
