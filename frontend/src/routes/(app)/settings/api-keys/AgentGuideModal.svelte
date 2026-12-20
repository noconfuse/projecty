<script lang="ts">
  /**
   * Agent 接入指南弹窗 —— API Key 页的「第一步该做什么」。
   *
   * 设计取舍:完整手册(`/manual/agent`)信息量大且含概念性内容,新用户进去容易迷路。
   * 这里只给**可抄作业的 2 步**(命令/配置里的服务器地址已替换为当前 origin):
   * ① 创建 Key ② 安装并配置 MCP 插件。文案求简 —— 命令、配置、路径是主体,
   * 「为什么这么做」的解释一律收进 hover title,用留白代替解说段落(用户产品铁律)。
   * MCP 客户端配置按客户端逐一给出真实格式(JSON/TOML/JSONC 各不相同),选自己的客户端照抄。
   * 底部有「打开完整手册」作为深入入口;「角色技能包」是切到本地页签,不算外跳。
   */
  import Modal from '$lib/components/Modal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { copyText } from '$lib/utils/clipboard';
  import { listAgentSkills } from '$lib/api/agent_skills';
  import type { AgentSkill } from '$lib/api/types';

  let { open = false, onClose }: { open?: boolean; onClose: () => void } = $props();

  /**
   * 两个页签（docs/17 §3.1）：① 接入配置 ② 角色技能包。
   *
   * 为什么要 ②：`instructions`（5 条铁律）走 initialize 字段自动注入，但那是协议可选项，
   * 多数客户端不落地 —— 手动粘贴的客户端只能自己带上。没有 ② 的时候，第 2 步让用户
   * 「粘技能包」，可界面上没有可粘的东西。
   */
  let tab = $state<'setup' | 'skills'>('setup');

  let skills = $state<AgentSkill[] | null>(null);
  let skillError = $state('');
  // 展开中的技能名：一次只摊开一份，避免整页变成几万字。
  let expanded = $state<string | null>(null);

  /** 后端只给 `name`（role-pm 这种），中文名在这里映射 —— 角色清单的唯一事实源仍是 `/agent-skills`。 */
  const SKILL_LABELS: Record<string, string> = {
    instructions: '操作铁律',
    'global-rules': '接入导航',
    'role-product': '产品经理',
    'role-pm': '项目负责人',
    'role-eng-manager': '研发经理',
    'role-dev': '研发',
    'role-qa': 'QA',
  };
  const COMMON = ['instructions', 'global-rules'];
  const commonSkills = $derived((skills ?? []).filter((s) => COMMON.includes(s.name)));
  const roleSkills = $derived((skills ?? []).filter((s) => !COMMON.includes(s.name)));

  async function loadSkills() {
    if (skills) return;
    skillError = '';
    try {
      skills = (await listAgentSkills()).data;
    } catch (e) {
      skillError = e instanceof Error ? e.message : '加载失败';
    }
  }

  /** 页签与「粘技能包」那步都走这里：切过去的同时把数据取回来。 */
  function showSkills() {
    tab = 'skills';
    void loadSkills();
  }

  function retrySkills() {
    skills = null;
    void loadSkills();
  }

  const origin = window.location.origin;

  /**
   * 插件可执行文件路径 —— 配置里 command 写哪。
   *
   * 真实文件一律装在用户目录(`~/.projecty/bin/`)：它每次被客户端拉起时会自检版本、
   * 原地替换自己，写进系统目录既不该提权、也换不了。
   * macOS / Linux 的客户端通常不展开 `~`，所以 command 写 `/bin/sh`，由它拼出真实路径；
   * Windows 配置里直接写用户目录（带 `.exe`）。
   */
  const unixMcpShell = '/bin/sh';
  const unixMcpArgs = ['-c', 'exec "$HOME/.projecty/bin/projecty-mcp" "$@"', '--'];
  const winBinPath = '%USERPROFILE%\\.projecty\\bin\\projecty-mcp.exe';

  /**
   * 安装/卸载命令都是服务端生成的一键脚本：只装 MCP 插件、不装本机运行器。
   * Windows 给原生 PowerShell 命令(不要求装 Git Bash),macOS/Linux 保持 `| sh`。
   * 平台切换放在面板标题右侧，同时驱动安装命令、配置 command 路径、配置位置，三者不能各看各的。
   */
  const hint =
    (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform ??
    navigator.platform ??
    navigator.userAgent;
  const guess = /win/i.test(hint) ? 'win' : 'unix';
  let osMcp = $state<'unix' | 'win'>(guess);
  const isWindowsMcp = $derived(osMcp === 'win');

  const installCmd = $derived(
    isWindowsMcp
      ? `irm ${origin}/api/v1/agent-skills/mcp/install.ps1 | iex`
      : `curl -fsSL ${origin}/api/v1/agent-skills/mcp/install.sh | sh`
  );

  const uninstallMcpCmd = $derived(
    isWindowsMcp
      ? `irm ${origin}/api/v1/agent-skills/uninstall.ps1 | iex`
      : `curl -fsSL ${origin}/api/v1/agent-skills/uninstall.sh | sh`
  );
  const uninstallTitle = '删除程序、配置和日志；历史、记忆、技能保留。';

  // ── 各客户端 MCP 配置 ──────────────────────────────────────────────
  // 各家的配置格式并不通用:Claude/Cursor/Windsurf/Pi/Trae/WorkBuddy 吃 mcpServers JSON,
  // Codex CLI 是 TOML,OpenCode 是自家 JSONC(mcp 字段、command 数组、environment)。
  // 写错格式客户端会静默忽略 —— 所以按客户端逐一给真实配置。
  // goose 是内置集成(桌面端启用后自动写入配置),不在此列。
  type Client = {
    label: string;
    /** 配置写到哪(GUI 类客户端写操作入口)。两种平台路径不同时给两份。 */
    where: string;
    whereWin?: string;
    snippet: () => string;
  };

  /** 配置里的 command / args 必须跟着平台走：Windows 直接写 exe，Unix 走一层 sh 展开 `$HOME`。 */
  const mcpCmd = $derived(isWindowsMcp ? winBinPath : unixMcpShell);
  const mcpArgs = $derived(isWindowsMcp ? [] : unixMcpArgs);
  const tomlLiteral = (s: string) => `'${s.replace(/'/g, "''")}'`;
  const mcpEntry = () => ({
    command: mcpCmd,
    ...(mcpArgs.length ? { args: mcpArgs } : {}),
    env: { PROJECTY_API_URL: origin, PROJECTY_API_KEY: 'proj_刚创建的Key' },
  });

  const mcpServersJson = () => JSON.stringify({ mcpServers: { projecty: mcpEntry() } }, null, 2);

  const CLIENTS: Client[] = [
    {
      label: 'Claude Desktop',
      where: '~/Library/Application Support/Claude/claude_desktop_config.json',
      whereWin: '%APPDATA%\\Claude\\claude_desktop_config.json',
      snippet: mcpServersJson,
    },
    {
      label: 'Codex CLI',
      where: '~/.codex/config.toml',
      snippet: () =>
        [
          '[mcp_servers.projecty]',
          `command = ${tomlLiteral(mcpCmd)}`,
          ...(mcpArgs.length ? [`args = [${mcpArgs.map(tomlLiteral).join(', ')}]`] : []),
          '',
          '[mcp_servers.projecty.env]',
          `PROJECTY_API_URL = "${origin}"`,
          'PROJECTY_API_KEY = "proj_刚创建的Key"',
        ].join('\n'),
    },
    { label: 'Cursor', where: '~/.cursor/mcp.json', snippet: mcpServersJson },
    {
      label: 'OpenCode',
      where: '~/.config/opencode/opencode.jsonc',
      snippet: () =>
        JSON.stringify(
          { mcp: { projecty: { type: 'local', command: [mcpCmd, ...mcpArgs], environment: { PROJECTY_API_URL: origin, PROJECTY_API_KEY: 'proj_刚创建的Key' } } } },
          null,
          2
        ),
    },
    { label: 'Windsurf', where: '~/.codeium/windsurf/mcp_config.json', snippet: mcpServersJson },
    { label: 'Pi Agent', where: '~/.pi/agent/mcp.json', snippet: mcpServersJson },
    {
      label: 'Trae',
      where: 'Settings → MCP → 添加 → 手动添加,粘贴这段 JSON',
      snippet: mcpServersJson,
    },
    {
      label: 'WorkBuddy',
      where: 'Settings → MCP Servers → Add,粘贴这段 JSON',
      snippet: mcpServersJson,
    },
  ];

  let clientLabel = $state('Claude Desktop');
  const client = $derived(CLIENTS.find((c) => c.label === clientLabel) ?? CLIENTS[0]);
  const clientSnippet = $derived(client.snippet());
  const clientWhere = $derived(isWindowsMcp ? (client.whereWin ?? client.where) : client.where);

  /** 复制反馈只换按钮图标(copy→check/alert),不弹 toast —— toast 会把注意力从正在抄的配置上拽走。 */
  let copied = $state<string | null>(null);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  async function doCopy(key: string, text: string) {
    const ok = await copyText(text);
    copied = ok ? key : `!${key}`;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied = null), 1600);
  }
  const copyIcon = (key: string) =>
    copied === key ? 'check' : copied === `!${key}` ? 'alert' : 'copy';
  const copyTitle = (key: string, base: string) =>
    copied === key ? '已复制' : copied === `!${key}` ? '复制失败，请手动选择' : base;
</script>

{#snippet skillRow(s: AgentSkill)}
  <div class="skill">
    <div class="skill-head">
      <div class="skill-title">
        <strong>{SKILL_LABELS[s.name] ?? s.name}</strong>
        <code>{s.name}</code>
      </div>
      <div class="skill-actions">
        <button type="button" class="mini" onclick={() => (expanded = expanded === s.name ? null : s.name)}>
          {expanded === s.name ? '收起' : '查看'}
        </button>
        <button type="button" class="mini icon-btn" onclick={() => void doCopy(`skill:${s.name}`, s.content)} title={copyTitle(`skill:${s.name}`, '复制技能内容')} aria-label="复制技能内容">
          <Icon name={copyIcon(`skill:${s.name}`)} size={13} />
        </button>
      </div>
    </div>
    <p class="skill-desc">{s.description}</p>
    {#if expanded === s.name}
      <div class="code"><pre><code>{s.content}</code></pre></div>
    {/if}
  </div>
{/snippet}

<Modal {open} title="Agent 接入指南" width={760} {onClose}>
  <div class="tabs" role="tablist">
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'setup'}
      class:active={tab === 'setup'}
      onclick={() => (tab = 'setup')}>接入配置</button
    >
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'skills'}
      class:active={tab === 'skills'}
      onclick={showSkills}>角色技能包</button
    >
  </div>

  {#if tab === 'setup'}
  <div class="guide">
    <section class="step">
      <h3><span class="num">1</span>创建 API Key</h3>
      <p title="不同用途各发一把，出问题只吊销那一把。">在本页右上「＋ 创建 API Key」。</p>
    </section>

    <section class="step">
      <h3><span class="num">2</span>安装并配置 MCP 插件</h3>

      <div class="way">
        <h4>
          MCP 插件
          <span class="os-switch" role="group" aria-label="安装平台">
            <button type="button" class:active={!isWindowsMcp} onclick={() => (osMcp = 'unix')}>mac / linux</button>
            <button type="button" class:active={isWindowsMcp} onclick={() => (osMcp = 'win')}>windows</button>
          </span>
        </h4>

        <p class="sub">安装插件</p>
        <div class="code" title="装一次即可，插件启动会自检更新。">
          <pre><code>{installCmd}</code></pre>
          <button type="button" class="copy" onclick={() => void doCopy('install', installCmd)} title={copyTitle('install', '复制安装命令')} aria-label="复制安装命令">
            <Icon name={copyIcon('install')} size={14} />
          </button>
        </div>

        <p class="sub">卸载</p>
        <div class="code" title={uninstallTitle}>
          <pre><code>{uninstallMcpCmd}</code></pre>
          <button type="button" class="copy" onclick={() => void doCopy('uninstall-mcp', uninstallMcpCmd)} title={copyTitle('uninstall-mcp', '复制卸载命令')} aria-label="复制卸载命令">
            <Icon name={copyIcon('uninstall-mcp')} size={14} />
          </button>
        </div>

        <p class="sub">配置客户端</p>
        <div class="platform-tabs" role="tablist">
          {#each CLIENTS as c (c.label)}
            <button
              type="button"
              role="tab"
              aria-selected={clientLabel === c.label}
              class:active={clientLabel === c.label}
              onclick={() => (clientLabel = c.label)}
            >{c.label}</button>
          {/each}
        </div>
        <div class="code">
          <pre><code>{clientSnippet}</code></pre>
          <button type="button" class="copy" onclick={() => void doCopy('snippet', clientSnippet)} title={copyTitle('snippet', '复制配置')} aria-label="复制客户端配置">
            <Icon name={copyIcon('snippet')} size={14} />
          </button>
        </div>
        <p class="where" title="改完重启客户端生效。">{clientWhere}</p>

        <button type="button" class="link way-link" onclick={showSkills}>角色技能包 →</button>
      </div>
    </section>
  </div>
  {:else}
  <div class="guide">
    <p class="lead" title="五条硬约束每次连接自动注入；支持 prompts 的客户端也会自己取角色规范。">取不到的客户端，复制正文贴进 system prompt 或规则文件。</p>

    {#if skillError}
      <p class="empty">技能包加载失败:{skillError}<button type="button" class="link" onclick={retrySkills}>重试</button></p>
    {:else if !skills}
      <p class="empty">加载中…</p>
    {:else}
      <section class="skills">
        <h4 title="先粘这两份，再粘下面与你身份匹配的一份">通用 · 所有人</h4>
        {#each commonSkills as s (s.name)}
          {@render skillRow(s)}
        {/each}
      </section>

      <section class="skills">
        <h4 title="一人多角色时取当前任务最贴近的那份，不要全粘">角色 · 按身份取一份</h4>
        {#each roleSkills as s (s.name)}
          {@render skillRow(s)}
        {/each}
      </section>
    {/if}
  </div>
  {/if}

  {#snippet footer()}
    <a class="btn btn-secondary" href="/manual/agent" target="_blank" rel="noreferrer">打开完整手册</a>
    <button type="button" class="btn btn-primary" onclick={onClose}>开始接入</button>
  {/snippet}
</Modal>

<style>
  /* 顶部两个页签:接入配置 / 角色技能包。样式与下面的客户端 tab 同源但不共用类 ——
     层级不同(页面级 vs 步骤内),共用一个类会让两处改动互相牵连。 */
  .tabs {
    display: flex;
    gap: 4px;
    margin-bottom: 18px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .tabs button {
    padding: 6px 12px;
    border: none;
    border-bottom: 2px solid transparent;
    background: none;
    font-size: 13px;
    color: var(--color-text-secondary);
    cursor: pointer;
  }
  .tabs button.active {
    color: var(--color-text);
    border-bottom-color: var(--color-primary);
    font-weight: 600;
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    font-size: inherit;
    color: var(--color-primary);
    cursor: pointer;
    text-decoration: underline;
  }

  /* minmax(0,1fr) 钉死单列轨道，避免技能包正文的超长行把 grid 列撑宽；
     min-width:0 覆盖整条包裹链（.skills/.skill 之前漏了，导致提示词撑破弹窗）。 */
  .guide { display: grid; grid-template-columns: minmax(0, 1fr); gap: 20px; }
  .step, .way, .code, .skills, .skill { min-width: 0; }

  .step h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 8px;
    font-size: 14px;
    font-weight: 600;
  }
  .num {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--color-primary-soft);
    color: var(--color-primary);
    font-size: 12px;
    font-weight: 700;
    flex-shrink: 0;
  }
  .step p { margin: 0; font-size: 13px; line-height: 1.7; color: var(--color-text-secondary); }

  .way {
    margin-top: 12px;
    padding: 12px 14px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
  }
  .way h4 { margin: 0 0 4px; font-size: 13px; font-weight: 600; display: flex; align-items: center; gap: 8px; }
  /* 平台切换贴在每个面板标题右侧(独立控制,不共用)。做成行内小段控件,
     不新增说明文字 —— 选中态自己说明当前看的是哪套命令。 */
  .os-switch {
    display: inline-flex;
    margin-left: auto;
    padding: 1px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
  }
  .os-switch button {
    padding: 1px 8px;
    border: none;
    border-radius: calc(var(--radius-sm) - 1px);
    background: none;
    font-size: 11px;
    font-weight: 500;
    color: var(--color-text-muted);
    cursor: pointer;
  }
  .os-switch button.active {
    background: var(--color-primary-soft);
    color: var(--color-primary);
    font-weight: 600;
  }
  .sub { margin: 12px 0 6px !important; font-size: 12px !important; font-weight: 600; color: var(--color-text) !important; }
  .where { margin-top: 6px !important; font-size: 12px !important; color: var(--color-text-muted) !important; }
  .where { overflow-wrap: anywhere; }
  .way-link { margin-top: 12px; }

  /* 不换行 + 横向滚动:客户端 tab 有 8 个,一行放不下时滚动而不是堆叠。 */
  .platform-tabs { display: flex; flex-wrap: nowrap; gap: 4px; margin-bottom: 6px; overflow-x: auto; }
  .platform-tabs button {
    flex-shrink: 0;
    white-space: nowrap;
    padding: 3px 10px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    background: none;
    font-size: 12px;
    color: var(--color-text-secondary);
    cursor: pointer;
  }
  .platform-tabs button.active {
    background: var(--color-primary-soft);
    color: var(--color-primary);
    border-color: transparent;
    font-weight: 600;
  }

  .code { position: relative; margin-top: 6px; }
  .code pre {
    margin: 0;
    padding: 10px 12px;
    padding-right: 56px;
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    overflow-x: auto;
  }
  .code code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; line-height: 1.6; white-space: pre; }
  .code .copy {
    position: absolute;
    top: 6px;
    right: 6px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    background: var(--color-surface);
    color: var(--color-text-secondary);
    cursor: pointer;
  }
  .code .copy:hover { color: var(--color-text); border-color: var(--color-border); }

  /* ── 角色技能包 ── */
  .lead { margin: 0; font-size: 13px; line-height: 1.7; color: var(--color-text-secondary); }
  .empty { margin: 0; font-size: 13px; color: var(--color-text-muted); }

  .skills h4 { margin: 0; font-size: 13px; font-weight: 600; }

  .skill {
    padding: 10px 12px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
  }
  .skill + .skill { margin-top: 8px; }
  .skill-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .skill-title { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .skill-title strong { font-size: 13px; }
  .skill-title code { font-size: 11px; color: var(--color-text-muted); }
  .skill-actions { display: flex; gap: 6px; flex-shrink: 0; }
  .mini {
    padding: 2px 8px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    background: var(--color-surface);
    font-size: 11px;
    color: var(--color-text-secondary);
    cursor: pointer;
  }
  .mini:hover { color: var(--color-text); border-color: var(--color-border); }
  .mini.icon-btn { display: inline-flex; align-items: center; justify-content: center; width: 23px; padding: 2px 0; }
  .skill-desc { margin: 4px 0 0; font-size: 12px; line-height: 1.6; color: var(--color-text-muted); }

  /* 展开的提示词是自然语言长文,不是代码命令:让它按词折行(pre-wrap)而不是
     white-space:pre 强制单行再横向滚。超长 token/URL 用 anywhere 允许断行,
     这样再长的行也不会把 pre 撑宽 → 彻底杜绝弹窗被撑出横向滚动条。
     只作用于 .skill 内,setup 页签的命令/JSON 代码块仍保留原样(需横向滚动看全貌)。 */
  .skill .code pre { overflow-x: visible; }
  .skill .code code { white-space: pre-wrap; overflow-wrap: anywhere; word-break: break-word; }
</style>
