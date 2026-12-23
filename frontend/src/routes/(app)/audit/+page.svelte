<script lang="ts">
  import { onMount } from 'svelte';
  import { page } from '$app/state';
  import { listAdminLogs, getAdminLogStats, listAdminLogAnomalies, getAuditIntegrity, listRuleIgnores, createRuleIgnore, deleteRuleIgnore, listAgentEgress, type AgentEgressEvent, listAgentRunTraces, getAgentRunTrace, type AgentRunTrace, listAgentRisk, type AgentRiskRow, listKeyRisks, type KeyRiskRow } from '$lib/api/audit';
  import { getCapabilities } from '$lib/api/capabilities';
  import { listProjects, listProjectMembers } from '$lib/api/projects';
  import { listMyApiKeys, revokeApiKey } from '$lib/api/api_keys';
  import { ApiClientError } from '$lib/api/client';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import EnterpriseGate from '$lib/components/EnterpriseGate.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import Pager from '$lib/components/Pager.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import RiskBadge, { maxRiskLevel } from '$lib/components/audit/RiskBadge.svelte';
  import AuditDetailModal from '$lib/components/audit/AuditDetailModal.svelte';
  import ReviewLogModal from '$lib/components/audit/ReviewLogModal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { humanizeAction, humanizeSummary } from '$lib/components/audit/action-labels';
  import { ruleOf, A_RULES, H_RULES, E_RULES, RULE_CATALOG, type RuleCatalogItem } from '$lib/features/audit/rule-catalog';
  import type { AdminLogStats, AnomalyEvent, AuditIntegrity, OperationLog, ProjectView, ApiKeyView, RuleIgnore } from '$lib/api/types';

  const PAGE_SIZE = 50;

  // —— 企业版能力（后端构建期固化，前端只读结论）——
  // 默认 true 让企业版首屏不闪购买门；社区版拿到 false 后立刻收敛。
  // 企业功能的加载函数全部以它为闸门：社区版不发起那些已被后端 gate 掉的请求（避免 404 噪音）。
  let enterprise = $state(true);
  // 审计风险规则（H/A 系列）判定能力，独立于总开关：社区版构建不含判定代码。
  let auditRisk = $state(true);
  let capsLoaded = $state(false);
  async function loadCapabilities() {
    try {
      const res = await getCapabilities();
      enterprise = res.data.enterprise;
      auditRisk = res.data.features.audit_risk;
    } catch {
      // 探测失败按社区版收敛：宁可显示购买门，也不让 404 污染页面。
      enterprise = false;
      auditRisk = false;
    } finally {
      capsLoaded = true;
    }
  }

  // —— Tab 切换（三视图：活动 / 风险 / 规则） ——
  type Tab = 'activity' | 'risk' | 'rules';
  let activeTab = $state<Tab>('activity');

  // —— 活动视图的来源：全部 / 云端操作 / Agent 出站 / 执行链路 ——
  type ActivitySource = 'all' | 'cloud' | 'egress' | 'chain';
  let activitySource = $state<ActivitySource>('all');
  const activitySourceOptions = [
    { value: 'all', label: '全部' },
    { value: 'cloud', label: '云端操作' },
    { value: 'egress', label: 'Agent 出站' },
    { value: 'chain', label: '执行链路' },
  ];

  // —— Agent 执行链路数据（docs/07 P2）：网站端 E 系列规则已跑好，前端只展示结论 + 步骤时间线 ——
  let chainTraces = $state<AgentRunTrace[]>([]);
  let chainLoading = $state(false);
  let chainLoaded = $state(false);
  let chainRisk = $state('');
  let chainDetail = $state<AgentRunTrace | null>(null);
  // Agent 级风险汇总：按凭证属主聚合（规则映射，不评分）
  let chainAgents = $state<AgentRiskRow[]>([]);
  async function loadAgentRisk() {
    if (!capsLoaded || !enterprise) return;
    try {
      const res = await listAgentRisk(7);
      chainAgents = res.data ?? [];
    } catch { /* 静默：汇总失败不影响链路列表 */ }
  }
  // —— 处置台：按 (Key, Agent 类型) 聚合的风险，超管可直接撤销 Key ——
  let keyRisks = $state<KeyRiskRow[]>([]);
  let keyRisksLoading = $state(false);
  let keyRisksLoaded = $state(false);
  let keyRiskBusy = $state('');
  async function loadKeyRisks() {
    if (!capsLoaded || !enterprise) return;
    keyRisksLoading = true;
    try {
      const res = await listKeyRisks(7);
      keyRisks = res.data ?? [];
      keyRisksLoaded = true;
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '加载处置台失败');
    } finally { keyRisksLoading = false; }
  }
  async function openEvidence(runId: string) {
    try {
      const res = await getAgentRunTrace(runId);
      chainDetail = res.data;
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '加载链路详情失败');
    }
  }

  async function revokeKey(row: KeyRiskRow) {
    if (!row.key_id) return;
    const ok = await confirmDialog({
      title: '撤销 API Key',
      message: `将立即撤销「${row.owner_name}」的 Key「${row.key_name}」(${row.key_prefix}…)，该 Agent 的调用会立刻失效。确认撤销？`,
      confirmLabel: '撤销',
      danger: true,
    });
    if (!ok) return;
    keyRiskBusy = row.key_id;
    try {
      await revokeApiKey(row.key_id);
      toast.success('已撤销 Key');
      await loadKeyRisks();
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '撤销失败');
    } finally { keyRiskBusy = ''; }
  }

  async function loadChains() {
    if (!capsLoaded || !enterprise) return;
    chainLoading = true;
    try {
      const res = await listAgentRunTraces(chainRisk ? { risk: chainRisk } : {});
      chainTraces = res.data ?? [];
      chainLoaded = true;
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '加载执行链路失败');
    } finally { chainLoading = false; }
  }
  function switchChainRisk(v: string) { chainRisk = v; void loadChains(); }
  async function openChain(t: AgentRunTrace) {
    try {
      const res = await getAgentRunTrace(t.run_id);
      chainDetail = res.data;
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '加载链路详情失败');
    }
  }
  /// 展示层兜底脱敏：服务端已打码，这里再兜一道历史明文数据。
  /// 只打凭据值，保留 base64/tar 等关键词。
  function redactStep(s: string): string {
    return s
      .replace(/-----BEGIN [^-]*PRIVATE KEY-----[\s\S]*?-----END [^-]*PRIVATE KEY-----/g, '[PRIVATE KEY]')
      .replace(/\b(sk-ant-|sk-proj-|sk-|AKIA|ASIA|ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|glpat-|xox[baprs]-|AIza|ya29\.|SG\.|pk_(?:live|test)_|sk_(?:live|test)_|npm_|pypi-)[A-Za-z0-9_/+=-]{8,}/g, '$1••••');
  }

  // —— Agent 出站审计 tab（docs/07 P2）：风险标签直接来自助手侧 rule 映射，不另算指数 ——
  let egEvents = $state<AgentEgressEvent[]>([]);
  let egLoading = $state(false);
  let egLoaded = $state(false);
  let egRisk = $state('');
  async function loadEgress() {
    if (!capsLoaded || !enterprise) return;
    egLoading = true;
    try {
      const res = await listAgentEgress(egRisk ? { risk: egRisk, limit: 200 } : { limit: 200 });
      egEvents = res.data ?? [];
      egLoaded = true;
    } catch (e) {
      toast.error(e instanceof Error ? e.message : '加载 Agent 出站审计失败');
    } finally {
      egLoading = false;
    }
  }
  function switchEgressRisk(v: string) { egRisk = v; void loadEgress(); }

  // —— 异常事件 tab（docs/14 二期：独立窗口回看，与 list tab 的 24h 迷你卡互不干扰） ——
  let anomalyWindow = $state<'30m' | '24h' | '7d'>('24h');
  let anomalyTabEvents = $state<AnomalyEvent[]>([]);
  let anomalyTabLoading = $state(false);
  let anomalyTabLoaded = $state(false);

  const windowOptions = [
    { value: '30m', label: '近 30 分钟' },
    { value: '24h', label: '近 24 小时' },
    { value: '7d',  label: '近 7 天' },
  ];

  // A 系列规则中文名（docs/14 §3、docs/16 §3、docs/18 §4）
  const RULE_LABELS: Record<string, string> = {
    A1: '状态震荡', A2: '同字段反复修改', A3: '重复创建', A4: '批量滥用', A5: '高频调用',
    A7: '人机冲突', A8: '规则拒绝风暴', A9: '顺序颠倒', A11: '文档编辑震荡', A12: '删后重建',
    A13: '急性拒绝突发', A14: '状态 churn', A15: '紧急切断绕过',
  };

  async function loadAnomalyTab() {
    // 社区版构建不含 A 系列判定，不发异常检测请求（避免无谓 404/空数据噪音）。
    if (!capsLoaded || !auditRisk) return;
    anomalyTabLoading = true;
    try {
      const resp = await listAdminLogAnomalies({
        projectId: viewMode !== 'member' && selectedProjectId ? selectedProjectId : undefined,
        window: anomalyWindow,
      }).catch(() => null);
      anomalyTabEvents = resp?.data.items ?? [];
      anomalyTabLoaded = true;
    } finally {
      anomalyTabLoading = false;
    }
  }

  function switchTab(tab: Tab) {
    // 角色可见性：普通成员只有活动；项目负责人有活动+风险；超管三者都有
    if (!visibleTabs.some((t) => t.id === tab)) tab = 'activity';
    activeTab = tab;
    if (tab === 'risk') {
      if (!anomalyTabLoaded) void loadAnomalyTab();
      void loadAgentRisk();
      if (viewMode === 'admin' && !keyRisksLoaded) void loadKeyRisks();
    }
    if (tab === 'rules' && ruleIgnores.length === 0) void loadRuleIgnores();
    if (tab === 'activity') loadActivity();
  }

  /** 活动视图：按来源拉对应数据；「全部」把三类数据都拉回来在前端合并时间线。 */
  function loadActivity() {
    if (activitySource === 'cloud') { void loadList(1); return; }
    if (activitySource === 'egress') { void loadEgress(); return; }
    if (activitySource === 'chain') { void loadChains(); return; }
    void Promise.all([loadList(1), loadEgress(), loadChains()]);
  }

  function switchActivitySource(v: string) {
    activitySource = v as ActivitySource;
    loadActivity();
  }

  // —— 异常事件 →「查看关联日志」跳转过滤（docs/18 §4） ——
  // 聚合事件没有 actor_user_id（按 task/api_key 分组的窗口事件,不是单人行为）;
  // 能用来精确定位命中日志的维度是 task_id / api_key_id + 事件时间窗(since~until)。
  // projectId 记录事件所属项目:用户手动切项目后,旧事件的关联过滤就不再适用(见 $effect 清理)。
  let linkedFilter = $state<{ projectId: string | null; taskId?: string; apiKeyId?: string; since: string; until: string; label: string } | null>(null);

  // 「查看关联日志」：带上事件的 task_id / api_key_id / 时间窗切回审计列表并自动筛选。
  // ⚠️ 必须显式 loadList(1)：$effect 只盯 viewMode/selectedProjectId,
  //    同一项目内连续点两条事件时 project 没变,不重拉就看不到新过滤的结果。
  function viewLogsFor(ev: AnomalyEvent) {
    if (ev.project_id) selectedProjectId = ev.project_id;
    linkedFilter = {
      projectId: ev.project_id,
      taskId: ev.task_id ?? undefined,
      apiKeyId: ev.api_key_id ?? undefined,
      since: ev.window_start,
      until: ev.window_end,
      label: `${ev.rule} ${RULE_LABELS[ev.rule] ?? ''} ${formatDay(ev.window_end)} ${formatClock(ev.window_start)}–${formatClock(ev.window_end)}`,
    };
    activitySource = 'cloud';
    activeTab = 'activity';
    void loadList(1);
  }

  // —— 「忽略该规则」：暂停某条内置规则的异常检测/告警（项目级或全局） ——
  let ruleIgnores = $state<RuleIgnore[]>([]);
  let ignoreBusy = $state('');

  async function loadRuleIgnores() {
    try {
      ruleIgnores = (await listRuleIgnores()).data ?? [];
    } catch { /* 忽略失败不影响页面 */ }
  }

  // —— 异常事件 →「查看规则」：跳到规则 tab 并定位到对应规则行 ——
  let rulesFocusRule = $state<string | null>(null);
  const ruleRowEls = $state<Record<string, HTMLElement>>({});
  function viewRule(rule: string) {
    rulesFocusRule = rule;
    // 规则 tab 只有超管可见（普通成员/项目负责人看不到），switchTab 会按可见性兜底
    switchTab('rules');
    if (ruleIgnores.length === 0) void loadRuleIgnores();
  }

  // 规则 tab 渲染完成后，滚动到被定位的规则行
  $effect(() => {
    if (activeTab === 'rules' && rulesFocusRule) {
      const el = ruleRowEls[rulesFocusRule];
      if (el) {
        el.scrollIntoView({ block: 'center', behavior: 'smooth' });
      }
    }
  });

  // —— 通知中心风险告警跳转（方案 A）：?tab=anomalies&focus=<task_key> 聚焦相关异常 ——
  // focus 是触发异常的任务 key；异常事件里有 task_key，能匹配的行高亮、其余弱化。
  const anomalyFocusTask = $derived(page.url.searchParams.get('focus'));
  // 高亮目标：与 focus 任务相关的异常事件（按 task_key 匹配）
  const focusedAnomalyKeys = $derived.by<string[]>(() => {
    const focus = anomalyFocusTask;
    if (!focus) return [];
    return anomalyTabEvents.filter((e) => e.task_key === focus).map((e) => `${e.rule}:${e.window_end}:${e.task_id ?? e.target_id ?? e.api_key_id ?? ''}`);
  });
  // 有 focus 时非匹配行弱化（dim），让聚焦行一眼可辨
  const anomalyFocusActive = $derived(Boolean(anomalyFocusTask));
  const anomalyRowEls = $state<Record<string, HTMLElement>>({});

  // 异常 tab 渲染完成后，滚动到第一个聚焦的异常行
  $effect(() => {
    if (activeTab === 'risk' && focusedAnomalyKeys.length && !anomalyTabLoading) {
      const first = focusedAnomalyKeys[0];
      const el = anomalyRowEls[first];
      if (el) {
        el.scrollIntoView({ block: 'center', behavior: 'smooth' });
      }
    }
  });

  async function unignore(id: string, rule: string) {
    if (ignoreBusy) return;
    if (!(await confirmDialog({ title: '恢复规则检测', message: `规则 ${rule} 将重新纳入异常检测与告警，确认恢复？`, confirmLabel: '恢复' }))) return;
    ignoreBusy = id;
    try {
      await deleteRuleIgnore(id);
      toast.success(`已恢复规则 ${rule}`);
      await Promise.all([loadAnomalyTab(), loadStats(), loadRuleIgnores()]);
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '恢复失败');
    } finally {
      ignoreBusy = '';
    }
  }

  // —— 视角三态（判定逻辑保留，用于决定数据源，不再展示给用户） ——
  type ViewMode = 'admin' | 'pm' | 'member';

  let hasManagedProjects = $state(false);
  let managedProjectOptions = $state<{ value: string; label: string }[]>([]);
  // 超管视角「项目」筛选下拉的选项(后端按权限返回全部项目);非超管不渲染这个下拉。
  let projectOptions = $state<{ value: string; label: string }[]>([]);

  const me = $derived(meStore.current);
  const isSuperAdmin = $derived(me?.system_role === 'super_admin');

  const viewMode = $derived.by<ViewMode>(() => {
    if (isSuperAdmin) return 'admin';
    if (hasManagedProjects) return 'pm';
    return 'member';
  });

  // —— 三视图按角色可见：普通成员只有活动；项目负责人有活动+风险；超管三者都有 ——
  const visibleTabs = $derived.by<{ id: Tab; label: string }[]>(() => {
    const all: { id: Tab; label: string }[] = [
      { id: 'activity', label: '活动' },
      { id: 'risk', label: '风险' },
    ];
    // 规则目录是 H/A/E 规则的展开说明，社区版不编译这些判定实现，
    // 留着 tab 只会让人误以为社区版能管规则。风险 tab 保留：它是购买门入口。
    if (auditRisk) all.push({ id: 'rules', label: '规则' });
    if (viewMode === 'admin') return all;
    if (viewMode === 'pm') return all.slice(0, 2);
    return all.slice(0, 1);
  });

  // —— 「规则」tab：内置规则目录 + 忽略状态管理（docs/19 配套，A+H 全量） ——
  // ruleIgnores 已有（list_rule_ignores）。按规则号聚合出各规则的忽略记录：
  const ignoresByRule = $derived.by<Record<string, RuleIgnore[]>>(() => {
    const m: Record<string, RuleIgnore[]> = {};
    for (const ig of ruleIgnores) (m[ig.rule] ??= []).push(ig);
    return m;
  });
  const ruleIgnoresBy = (rule: string) => ignoresByRule[rule] ?? [];
  const isRuleGloballyIgnored = (rule: string) => ruleIgnoresBy(rule).some((g) => g.global);

  /** 全局忽略一条规则（仅超管）。 */
  async function ignoreRuleGlobal(item: RuleCatalogItem) {
    if (!isSuperAdmin) { toast.error('全局忽略仅超管可用'); return; }
    const reason = await promptDialog({
      title: `全局忽略规则 ${item.rule}`,
      message: `将停止 ${item.name}（${item.rule}）在所有项目的检测与告警。可稍后在规则列表恢复。是否确认？`,
      label: '忽略原因（可选）',
      placeholder: '例如：该规则对本系统业务不适用',
      confirmLabel: '忽略',
    });
    if (reason === null) return;
    ignoreBusy = `g:${item.rule}`;
    try {
      await createRuleIgnore({ rule: item.rule, reason: reason.trim() || undefined });
      toast.success(`已全局忽略规则 ${item.rule}`);
      await loadRuleIgnores();
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '忽略失败');
    } finally {
      ignoreBusy = '';
    }
  }

  /** 在某个项目下忽略一条规则（项目 manager / 超管）。 */
  async function ignoreRuleInProject(item: RuleCatalogItem, projectId: string) {
    if (!projectId) { toast.error('请选择项目'); return; }
    ignoreBusy = `p:${item.rule}:${projectId}`;
    try {
      await createRuleIgnore({ rule: item.rule, project_id: projectId });
      toast.success(`已在项目 ${projectOptions.find((p) => p.value === projectId)?.label ?? projectId} 忽略规则 ${item.rule}`);
      await loadRuleIgnores();
    } catch (e) {
      toast.error(e instanceof ApiClientError ? e.message : '忽略失败');
    } finally {
      ignoreBusy = '';
    }
  }

  // 规则页项目级管理：每规则行的「项目选择」值（按规则号暂存，避免每行都开独立实例）。
  const ruleProjSel = $state<Record<string, string>>({});

  /** 规则页可选的「忽略于某项目」选项：超管全部项目，PM 自管项目。 */
  const projectIgnoreOptions = $derived(isSuperAdmin ? projectOptions : managedProjectOptions);

  const canManageRules = $derived(isSuperAdmin || hasManagedProjects);

  async function toggleRuleProjectId(item: RuleCatalogItem) {
    const pid = ruleProjSel[item.rule];
    if (!pid) { toast.error('请选择项目'); return; }
    const existing = ruleIgnoresBy(item.rule).find((g) => !g.global && g.project_id === pid);
    if (existing) {
      await unignore(existing.id, item.rule);
    } else {
      await ignoreRuleInProject(item, pid);
    }
  }

  // —— PM 视角: 选择哪个项目 ——
  let selectedProjectId = $state('');

  // —— 筛选状态 ——
  // keyword 是输入框里的即时值;appliedKeyword 是「已生效」的那个 —— 回车/提交才同步过去。
  // ⚠️ chips 行、重置按钮的可用态、空态文案都只看 appliedKeyword,
  //    否则打了一半字就会冒出一个还没生效的 chip(那是假话)。
  let keyword = $state('');
  let appliedKeyword = $state('');
  let requestSourceFilter = $state('');
  let currentPage = $state(1);

  const sourceOptions = [
    { value: '',     label: '全部来源' },
    { value: 'web',  label: 'Web' },
    { value: 'mcp',  label: 'MCP' },
    { value: 'openapi', label: 'OpenAPI' },
    { value: 'system',  label: 'System' },
  ];

  // —— 列表状态 ——
  let logs = $state<OperationLog[]>([]);
  let loading = $state(true);
  let total = $state(0);
  let hasMore = $state(false);

  // —— 统计用数据（从 200 条 MCP 日志聚合） ——
  // ⚠️ 这份**只喂「活跃 Agent」统计卡(Top 2)**，别接到活动时间线上。
  let statsLoading = $state(true);
  let statsLogs = $state<OperationLog[]>([]);
  let activeApiKeys = $state<ApiKeyView[]>([]);

  // —— 风险汇总与异常事件来自后端聚合接口（docs/14 §5.4），不在这 200 条里算 ——
  let riskSummary = $state<AdminLogStats['risk_summary'] | null>(null);
  let anomalies = $state<AnomalyEvent[]>([]);
  // 审计完整性快照（docs/13）。仅 super admin 可见,非超管调 403 → 静默 null。
  let auditIntegrity = $state<AuditIntegrity | null>(null);

  // —— 详情弹层 ——
  let detailOpen = $state(false);
  let activeLog = $state<OperationLog | null>(null);

  // —— 人工纠偏（撤回）弹窗 ——
  let reviewOpen = $state(false);
  let reviewTarget = $state<OperationLog | null>(null);

  // —— 辅助 ——
  // 「已生效的筛选条件」统一在这里收口:重置按钮的可用态、chips 行都读它。
  // 与任务页 (routes/(app)/tasks/+page.svelte) 的 activeChips 同一套形状。
  const activeChips = $derived.by(() => {
    const chips: { key: string; label: string; clear: () => void }[] = [];
    if (appliedKeyword.trim())
      chips.push({ key: 'kw', label: `关键词:${appliedKeyword.trim()}`,
        clear: () => { keyword = ''; appliedKeyword = ''; void loadList(1); } });
    if (requestSourceFilter)
      chips.push({ key: 'source',
        label: `来源:${sourceOptions.find((o) => o.value === requestSourceFilter)?.label ?? requestSourceFilter}`,
        clear: () => { requestSourceFilter = ''; void loadList(1); } });
    if (viewMode === 'admin' && selectedProjectId)
      chips.push({ key: 'project',
        label: `项目:${projectOptions.find((o) => o.value === selectedProjectId)?.label ?? selectedProjectId}`,
        clear: () => { selectedProjectId = ''; void loadList(1); } });
    if (linkedFilter)
      chips.push({ key: 'linked', label: `关联事件:${linkedFilter.label}`,
        clear: () => { linkedFilter = null; void loadList(1); } });
    return chips;
  });
  const hasFilter = $derived(activeChips.length > 0);
  const formatDay = (v: string) => new Date(v).toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' });
  const formatClock = (v: string) => new Date(v).toLocaleTimeString('zh-CN', { hour12: false });
  const shortKey = (prefix: string) => (prefix.length <= 12 ? prefix : `${prefix.slice(0, 12)}…`);

  // api_key_id → key_prefix。活跃 Agent 卡和列表的「API Key」列共用这一份,不各建各的。
  const keyPrefixMap = $derived(new Map(activeApiKeys.map((k) => [k.id, k.key_prefix] as const)));

  // 列表「API Key」列显示什么。
  // ⚠️ 这里以前是 shortKey(log.api_key_id),渲染出来是 `0198e2c1-a4b…` —— 那不是 key 前缀,
  //    是**内部 UUID 的截断**。而主键用的是 Uuid::now_v7(),前 48 位是创建时间戳:
  //    同一分钟建出来的 key,前 8~11 个字符一模一样。所以那一列不但难读,
  //    而且**区分不了不同的 key** —— 而「是哪个 key 干的」正是这一列唯一的用途,等于白给。
  // 现在分两种情况:
  //   能 resolve(自己的 key,listMyApiKeys 拿得到)→ 显示真前缀(pk_…);
  //   不能 resolve(超管看别人的 key)→ 只显示 UUID **尾部** 6 位,尾部才是随机位,至少能区分;
  //                                      完整 UUID 挂在 title 上。
  function keyLabel(log: OperationLog): string | null {
    if (!log.api_key_id) return null;
    return keyPrefixMap.get(log.api_key_id) ?? `…${log.api_key_id.slice(-6)}`;
  }
  const isKeyResolved = (log: OperationLog) => Boolean(log.api_key_id && keyPrefixMap.has(log.api_key_id));

  // —— Humanize helpers ——
  // 操作格只需要 emoji + 一个动作词。状态迁移不再单独渲染「待办 → 进行中」那个箭头:
  // 摘要句里已经是「把状态从「待办」改为「进行中」」,同一个事实没必要说两遍。
  // humanizeAction / humanizeSummary 统一收口在 audit/action-labels.ts(四处渲染共用一份映射)。

  function clearFilters() {
    keyword = '';
    appliedKeyword = '';
    requestSourceFilter = '';
    linkedFilter = null;
    // 超管的项目下拉是「筛选条件」,重置要清掉;
    // PM 的项目下拉是「看哪个项目」的范围,清掉会变成看不到任何项目。
    if (viewMode === 'admin') selectedProjectId = '';
    void loadList(1);
  }

  // —— 当前视角对应的筛选参数 ——
  const viewFilters = $derived(() => {
    const base: { keyword?: string; requestSource?: string; projectId?: string; actorUserId?: string; taskId?: string; apiKeyId?: string; since?: string; until?: string } = {
      keyword: appliedKeyword.trim() || undefined,
      requestSource: requestSourceFilter || undefined,
    };
    if (viewMode === 'member' && me?.id) base.actorUserId = me.id;
    // 项目维度:PM 是「看哪个项目」(范围)、超管是「筛选条件」—— 两者走同一个 projectId 参数。
    if ((viewMode === 'pm' || viewMode === 'admin') && selectedProjectId) base.projectId = selectedProjectId;
    // 异常事件跳转的关联过滤:task/api_key 维度 + 事件时间窗
    if (linkedFilter) {
      if (linkedFilter.taskId) base.taskId = linkedFilter.taskId;
      if (linkedFilter.apiKeyId) base.apiKeyId = linkedFilter.apiKeyId;
      base.since = linkedFilter.since;
      base.until = linkedFilter.until;
    }
    return base;
  });

  async function loadList(targetPage = 1) {
    loading = true;
    try {
      const response = await listAdminLogs(targetPage, PAGE_SIZE, viewFilters());
      logs = response.data.items;
      currentPage = response.data.page;
      total = response.data.total;
      hasMore = response.data.has_more;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '日志加载失败');
    } finally {
      loading = false;
    }
  }

  // —— 「只看 agent 活动」+「你能看到哪些项目」的范围 ——
  // 统计卡与「最近 Agent 活动」时间线共用同一份口径。
  // ⚠️ 刻意**不含**关键词 / 来源:那两样只作用于「审计列表」tab(见筛选行注释)。
  //    (原来这段内联在 loadStats 里,顺带修过一个潜在不一致:更早的版本读 viewFilters(),
  //     于是「先打字、再切项目」会让卡片突然套上关键词。)
  function scopeFilter(): { projectId?: string; actorUserId?: string; requestSource?: string } {
    const filter: { projectId?: string; actorUserId?: string; requestSource?: string } = { requestSource: 'mcp' };
    if (viewMode === 'member' && me?.id) filter.actorUserId = me.id;
    if (viewMode === 'pm' && selectedProjectId) filter.projectId = selectedProjectId;
    return filter;
  }

  // —— 活动视图「全部」来源：把云端操作 / Agent 出站 / 执行链路按时间合并成一条时间线 ——
  type ActivityItem =
    | { kind: 'log'; at: string; log: OperationLog }
    | { kind: 'egress'; at: string; ev: AgentEgressEvent }
    | { kind: 'chain'; at: string; tr: AgentRunTrace };
  const activityTimeline = $derived.by<ActivityItem[]>(() => {
    const items: ActivityItem[] = [];
    for (const l of logs) items.push({ kind: 'log', at: l.created_at, log: l });
    for (const e of egEvents) items.push({ kind: 'egress', at: e.occurred_at, ev: e });
    for (const t of chainTraces) items.push({ kind: 'chain', at: t.started_at, tr: t });
    items.sort((a, b) => (a.at < b.at ? 1 : a.at > b.at ? -1 : 0));
    return items.slice(0, 200);
  });

  // —— 统计: 拉 200 条 MCP 日志 + 活跃 API Keys, 前端聚合 ——
  async function loadStats() {
    statsLoading = true;
    try {
      // ⚠️ 统计卡是「页面级概览」,在筛选行**上方** —— 不能再跟着关键词/来源走,
      //    否则「下面筛选、上面的卡片跟着变」读起来是因果倒置。
      //    范围统一由 scopeFilter() 给(与「最近 Agent 活动」时间线同一份口径)。
      const statsFilter = scopeFilter();

      const [mcpResp, keysResp, statsResp, anomaliesResp, integrityResp] = await Promise.all([
        listAdminLogs(1, 200, statsFilter).catch(() => null),
        listMyApiKeys().catch(() => null),
        getAdminLogStats().catch(() => null),
        listAdminLogAnomalies({
          projectId: viewMode !== 'member' && selectedProjectId ? selectedProjectId : undefined,
        }).catch(() => null),
        // 仅超级管理员可访问（后端 403）：非超管根本不该发这个请求。
        isSuperAdmin ? getAuditIntegrity().catch(() => null) : Promise.resolve(null),
      ]);
      statsLogs = mcpResp?.data.items ?? [];
      activeApiKeys = keysResp?.data?.filter((k: ApiKeyView) => !k.revoked_at) ?? [];
      riskSummary = statsResp?.data.risk_summary ?? null;
      anomalies = anomaliesResp?.data.items ?? [];
      auditIntegrity = integrityResp?.data ?? null;
    } catch {
      // 静默
    } finally {
      statsLoading = false;
    }
  }

  // —— 统计卡 2: 🤖 活跃 Agent（按 api_key_id+name+model 分组 Top 2） ——
  type AgentRow = { groupKey: string; name: string; model: string; actor: string | null; keyPrefix: string; count: number };
  const topAgents = $derived.by(() => {
    const counts = new Map<string, AgentRow>();
    // keyPrefixMap 已提到上面(列表的「API Key」列也要用),这里不再自己建一份。
    for (const l of statsLogs) {
      // 不自造 "unknown":Agent 没自报身份时宁可不显示名字,也不要在界面上编一个。
      const name = l.agent_info?.name || '';
      const model = l.agent_info?.model || '';
      const gk = `${l.api_key_id || 'none'}::${name}::${model}`;
      const row = counts.get(gk);
      if (row) {
        row.count++;
      } else {
        counts.set(gk, {
          groupKey: gk,
          name,
          model,
          actor: l.actor_name,
          keyPrefix: l.api_key_id ? (keyPrefixMap.get(l.api_key_id) || '') : '',
          count: 1,
        });
      }
    }
    return [...counts.values()]
      .sort((a, b) => b.count - a.count)
      .slice(0, 2);
  });

  // —— 超管视角: 拉全部项目做「项目」筛选下拉的选项 ——
  // 后端 /projects 对超管返回全部项目、对普通用户只返回可见项目
  // (backend/src/modules/projects/service.rs:176),所以这里不必再做权限过滤。
  // page_size 上限 100(service.rs:43),分页拉齐;与下面 resolveManagedProjects 同款循环。
  async function loadProjectOptions() {
    if (!isSuperAdmin) return;
    try {
      const options: { value: string; label: string }[] = [];
      let page = 1;
      while (page <= 20) {
        const resp = await listProjects(page, 100).catch(() => null);
        if (!resp?.data) break;
        options.push(...resp.data.items.map((p) => ({ value: p.id, label: `${p.name} (${p.project_key})` })));
        if (!resp.data.has_more) break;
        page++;
      }
      projectOptions = options;
    } catch {
      projectOptions = [];
    }
  }

  // —— 判定 PM 视角: 遍历全部项目 → 看用户在哪些项目里是 manager ——
  async function resolveManagedProjects() {
    if (isSuperAdmin || !me) return;
    try {
      let page = 1;
      let allProjects: ProjectView[] = [];
      const maxPages = 20;
      while (page <= maxPages) {
        const resp = await listProjects(page, 100).catch(() => null);
        if (!resp?.data) break;
        allProjects.push(...resp.data.items);
        if (!resp.data.has_more) break;
        page++;
      }
      const memberChecks = await Promise.all(
        allProjects.map((p) =>
          listProjectMembers(p.project_key)
            // ⚠️ `!m.revoked_at` 不是多余的：`list_members` 会把「被移出项目的人」一并返回
            //    （SQL 的 direct 分支不过滤 revoked_at，role 仍写着 manager）。
            //    漏了它的后果：被移出项目的人仍被算成项目经理 ⇒ viewMode 锁死 'pm'
            //    ⇒ 他没有「全部项目」下拉，切不回「我的操作」；而列表请求带着已撤销的
            //    project_id ⇒ 后端过滤后返回空 ⇒ 界面「共 0 条」且不报错。
            //    口径镜像后端 `RevokedAt.is_null()`（audit/service.rs 的 managed_project_ids）。
            .then((r) => ({
              project: p,
              isManager: r.data.items.some(
                (m) => m.user_id === me.id && m.role === 'manager' && !m.revoked_at,
              ),
            }))
            .catch(() => ({ project: p, isManager: false })),
        ),
      );
      const managed = memberChecks.filter((c) => c.isManager).map((c) => c.project);
      hasManagedProjects = managed.length > 0;
      managedProjectOptions = managed.map((p) => ({ value: p.id, label: `${p.name} (${p.project_key})` }));
      selectedProjectId = managed[0]?.id ?? '';
    } catch {
      hasManagedProjects = false;
    }
  }

  // —— 每次视角/项目切换, 刷新列表 + 统计 ——
  let prevKey: string | null = null;
  $effect(() => {
    // capsLoaded 进 key：能力判定完成前不发任何请求（社区版没有 egress/trace/key-risks 路由，
    // 抢跑会打出 404 / 兜底页面），判定完成后 key 变化、本 effect 自动补拉一次。
    const key = `${viewMode}:${selectedProjectId}:${me?.id ?? ''}:${capsLoaded}`;
    if (prevKey === key) return;
    prevKey = key;
    if (!me || !capsLoaded) return;
    // 手动切了项目/视角后,旧事件的关联过滤不再适用。
    // viewLogsFor 同一次同步设置 selectedProjectId + linkedFilter,这里比较后相等,不会被误清。
    if (linkedFilter && linkedFilter.projectId !== (selectedProjectId || null)) linkedFilter = null;
    // 风险视图的数据范围跟着视角走：失效后若在 tab 上立即重拉，否则下次切入再拉
    anomalyTabLoaded = false;
    if (activeTab === 'risk') {
      void loadAnomalyTab();
      void loadAgentRisk();
    }
    void loadStats();
    if (activeTab === 'activity') loadActivity();
    else void loadList(1);
  });

  onMount(async () => {
    if (!me) return;
    // 先定能力再触发任何加载：enterprise 默认 true 是为了企业版首屏不闪，
    // 社区版必须先拿到 false 才能挡住后续对已 gate 接口（egress/trace/key-risks）的请求。
    await loadCapabilities();
    if (!isSuperAdmin) {
      await resolveManagedProjects();
    } else {
      await loadProjectOptions();
    }
    // 列表/统计/活动数据统一由上面的 $effect 触发（key 含 capsLoaded，能力判定完会拉一次）。
    // 深链（通知中心风险告警跳转）：?tab=anomalies → 风险视图
    // ⚠️ 放在角色判定之后：PM 的 hasManagedProjects 是异步解析的，提前切会被当成普通成员退回活动
    const initialTab = page.url.searchParams.get('tab');
    if (initialTab === 'anomalies' || initialTab === 'risk') switchTab('risk');
    else if (initialTab === 'rules') switchTab('rules');
    else if (initialTab === 'traces') switchTab('activity');
    if (auditRisk) void loadRuleIgnores();
    // 深链（H 系列风险告警通知跳转）：?log=<id> 拉取该日志并直接打开详情弹窗。
    // 与 ?tab= 独立：H 系列告警的载体是单条操作日志而非聚合异常事件。
    const focusLogId = page.url.searchParams.get('log');
    if (focusLogId) {
      try {
        const res = await listAdminLogs(1, 1, { id: focusLogId });
        const log = res.data.items[0];
        if (log) openDetail(log);
        else toast.error('未找到该告警对应的日志');
      } catch {
        // 审计接口仅超管可用：项目管理员点 H 系列告警会落到这里（既有限定，同异常事件 tab）
        toast.error('无法打开告警日志（审计列表仅超级管理员可查看）');
      }
    }
  });

  function openDetail(log: OperationLog) {
    activeLog = log;
    detailOpen = true;
  }

  // 人工纠偏入口：可撤回条件与后端 revert_log 前置检查一致（非 web 来源 + target 为 task）;
  // 已撤回过（corrected）的行不再给入口,改显示静态的「已纠偏」痕迹。
  function revertAvailable(log: OperationLog) {
    return log.request_source !== 'web' && log.target_type === 'task' && log.review_status !== 'corrected';
  }
  function openReview(log: OperationLog) {
    reviewTarget = log;
    reviewOpen = true;
  }
  // 撤回成功后原地更新该行的纠偏痕迹,不必整表重拉。
  function markReverted(log: OperationLog) {
    const hit = logs.find((l) => l.id === log.id);
    if (hit) hit.review_status = 'corrected';
  }
</script>

{#if !me}
  <LoadingState label="正在检查权限…" />
{:else}
  <!-- 页头:标题 + 一句说明;视图切换(列表 / 异常 / 最近 Agent 活动)放 **actions 槽** —— 靠右、和描述同一行,
       省掉单独占一行。⚠️ 唯一一条硬约束是「别把它塞进 .filter-bar」:.segmented 实测 30px,
       和筛选控件的 36px 摆同一条水平线上必然错位(components.css 筛选项注释里有明文)。
       放页头里(meta 行或 actions 槽)都不违反这条 —— actions 是 `align-items:flex-end`,
       所以 tab 底边会和描述对齐,不会顶到标题那一行去。 -->
  <PageHeader
    title="审计"
  >
    {#snippet actions()}
      <div class="segmented" role="tablist" aria-label="审计视图切换">
        {#each visibleTabs as t (t.id)}
          <button type="button" role="tab" class:active={activeTab === t.id} aria-selected={activeTab === t.id} onclick={() => switchTab(t.id)}>{t.label}</button>
        {/each}
      </div>
    {/snippet}
  </PageHeader>

  {#if activeTab === 'activity'}
  <!-- 统计卡:高风险项目 / 异常事件 24h / 活跃 Agent(原「待处理」卡已删:
       全站没有「标记已处理」动作,那个数字永远不会减少,是伪功能)。
       2026-10-02 视觉收敛:去掉了 emoji 图标和左侧 3px 彩条,改成标题前一个 6px 语义色圆点。
       理由 —— 三张卡各挂一个大 emoji 再加一根彩条,是把「严重程度」说了两遍,
       而且 #6236ff 那个紫不在 tokens.css 里,是硬编码的野生色。
       现在圆点用的是 token(--color-danger / --color-warning / --color-primary),
       而且 6px 圆点正是本文件「异常事件」列表早就用的那个写法(.anomaly-dot),风格自洽。 -->
  <div class="stats-grid" class:has-integrity={isSuperAdmin}>
    <div class="stats-card">
      <div class="card-head">
        <span class="card-dot danger"></span>
        <span class="card-title">高风险项目</span>
        {#if riskSummary && (riskSummary.critical_count > 0 || riskSummary.high_count > 0)}
          <span class="card-meta">严重 {riskSummary.critical_count} · 高 {riskSummary.high_count}</span>
        {/if}
      </div>
      {#if statsLoading}
        <div class="card-value">…</div>
      {:else if !riskSummary || riskSummary.top_projects.length === 0}
        <div class="card-empty"><Icon name="flag" size={14} />今日暂无高风险操作</div>
      {:else}
        <ul class="card-list">
          {#each riskSummary.top_projects as p}
            <li>
              <!-- 以前是 .slice(0, 16) —— JS 硬切,连省略号都没有,中文项目名会从中间断掉;
                   而且挂的 .mono 体是给 key/ID 用的,套在「项目名」上本身就不对。
                   改成 CSS 省略号,完整名字挂在 title 上。 -->
              <span class="project-name" title={p.project_name}>{p.project_name}</span>
              <span class="project-count">
                {#if p.critical_count > 0}<span class="crit-count">{p.critical_count} 严重</span>{/if}
                {#if p.critical_count > 0 && p.high_count > 0} · {/if}
                {#if p.high_count > 0}{p.high_count} 高{/if}
              </span>
            </li>
          {/each}
        </ul>
      {/if}
    </div>

    <div class="stats-card">
      <div class="card-head">
        <span class="card-dot warning"></span>
        <span class="card-title">异常事件 · 24h</span>
        {#if !statsLoading && anomalies.length > 0 && viewMode !== 'member'}
          <button type="button" class="card-more" onclick={() => switchTab('risk')}>全部 →</button>
        {/if}
      </div>
      {#if statsLoading}
        <div class="card-value">…</div>
      {:else if anomalies.length === 0}
        <div class="card-empty"><Icon name="clock" size={14} />暂无时序异常</div>
      {:else}
        <ul class="card-list">
          {#each anomalies.slice(0, 3) as ev}
            <li title={`${ev.rule} · ${ev.summary}`}>
              <span class="anomaly-summary">
                <span class="anomaly-dot" class:crit={ev.level === 'critical'} class:high={ev.level === 'high'} class:med={ev.level === 'medium'}></span>
                {ev.summary}
              </span>
              <span class="anomaly-time mono">{formatClock(ev.window_end)}</span>
            </li>
          {/each}
        </ul>
      {/if}
    </div>

    <div class="stats-card">
      <div class="card-head">
        <span class="card-dot primary"></span>
        <span class="card-title">活跃 Agent</span>
      </div>
      {#if statsLoading}
        <div class="card-value">…</div>
      {:else if topAgents.length === 0}
        <div class="card-empty"><Icon name="bot" size={14} />暂无活跃 agent</div>
      {:else}
        <ul class="card-list">
          {#each topAgents as a}
            <li>
              <span class="agent-id mono">
                {#if a.name}{a.name}{a.model ? `/${a.model}` : ''}{/if}
                {#if a.actor}{#if a.name}<span class="sep">·</span>{/if}{a.actor}{/if}
                {#if a.keyPrefix}{#if a.name || a.actor}<span class="sep">·</span>{/if}{shortKey(a.keyPrefix)}{/if}
              </span>
              <span class="agent-count">{a.count} 次调用</span>
            </li>
          {/each}
        </ul>
      {/if}
    </div>

    {#if isSuperAdmin}
    <div class="stats-card">
      <div class="card-head">
        <span
          class="card-dot"
          class:success={!auditIntegrity?.kill_switch_active}
          class:warning={auditIntegrity?.kill_switch_active}
        ></span>
        <span class="card-title">紧急切断</span>
      </div>
      {#if statsLoading}
        <div class="card-value">…</div>
      {:else if auditIntegrity?.kill_switch_active}
        <div class="card-value warn">已激活</div>
        <div class="card-sub">所有写操作已暂停</div>
      {:else}
        <div class="card-value">正常</div>
        <div class="card-sub">写操作正常运行</div>
      {/if}
    </div>
    {/if}

  </div>

  <!-- 活动视图：来源筛选（全部 / 云端操作 / Agent 出站 / 执行链路） -->
  <div class="filter-bar">
    <Dropdown
      class="boxed"
      value={activitySource}
      options={activitySourceOptions}
      placeholder="全部"
      ariaLabel="选择活动来源"
      onselect={switchActivitySource}
    />

    {#if activitySource === 'cloud'}
      <form class="filter-search" onsubmit={(event) => { event.preventDefault(); appliedKeyword = keyword; void loadList(1); }}>
        <input class="field" bind:value={keyword} placeholder="搜索摘要、动作、模块或请求 ID" aria-label="按关键词筛选日志" />
      </form>

      {#if viewMode === 'pm'}
        <Dropdown
          class="boxed"
          value={selectedProjectId}
          options={managedProjectOptions}
          placeholder="选择项目"
          ariaLabel="选择查看哪个项目"
          onselect={(v) => { selectedProjectId = v; void loadList(1); void loadStats(); }}
        />
      {/if}

      {#if viewMode === 'admin'}
        <Dropdown
          class="boxed project-filter"
          value={selectedProjectId}
          options={[{ value: '', label: '全部项目' }, ...projectOptions]}
          placeholder="全部项目"
          ariaLabel="按项目筛选"
          searchable
          onselect={(v) => { selectedProjectId = v; void loadList(1); }}
        />
      {/if}

      <Dropdown
        class="boxed"
        value={requestSourceFilter}
        options={sourceOptions}
        placeholder="全部来源"
        ariaLabel="按请求来源筛选"
        onselect={(v) => { requestSourceFilter = v; void loadList(1); }}
      />

      <button class="btn btn-secondary filter-reset" type="button" onclick={clearFilters} disabled={!hasFilter}>重置</button>
    {:else if activitySource === 'egress'}
      <Dropdown
        class="boxed"
        value={egRisk}
        options={[
          { value: '', label: '全部风险' },
          { value: 'high', label: '高危' },
          { value: 'warn', label: '警告' },
          { value: 'info', label: '信息' },
        ]}
        ariaLabel="按风险筛选出站事件"
        onselect={switchEgressRisk}
      />
    {:else if activitySource === 'chain'}
      <Dropdown
        class="boxed"
        value={chainRisk}
        options={[
          { value: '', label: '全部风险' },
          { value: 'critical', label: '临界' },
          { value: 'high', label: '高危' },
          { value: 'warn', label: '警告' },
          { value: 'info', label: '信息' },
        ]}
        ariaLabel="按风险筛选执行链路"
        onselect={switchChainRisk}
      />
    {/if}
  </div>

  {#if activitySource === 'all'}
    <!-- 统一时间线：云端操作 + Agent 出站 + 执行链路，按时间倒序 -->
    {#if (loading || egLoading || chainLoading) && activityTimeline.length === 0}
      <LoadingState label="正在加载活动…" />
    {:else if activityTimeline.length === 0}
      <EmptyState icon="log" title="暂无活动" />
    {:else}
      <section class="activity-panel">
        {#each activityTimeline as item (item.kind === 'log' ? `log:${item.log.id}` : item.kind === 'egress' ? `eg:${item.ev.id}` : `ch:${item.tr.id}`)}
          {#if item.kind === 'log'}
            {@const riskLevel = maxRiskLevel(item.log.risk_flags)}
            <div
              class="activity-row"
              class:clickable={true}
              class:critical={riskLevel === 'critical'}
              class:high={riskLevel === 'high'}
              role="button"
              tabindex="0"
              onclick={() => openDetail(item.log)}
              onkeydown={(e) => { if (e.target !== e.currentTarget) return; if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openDetail(item.log); } }}
            >
              <span class="log-time"><span class="log-day">{formatDay(item.at)}</span><span class="log-clock">{formatClock(item.at)}</span></span>
              <span class="activity-kind cloud">云端</span>
              <span class="log-summary" title={humanizeSummary(item.log)}>{humanizeSummary(item.log)}</span>
              <span class="risk-cell"><RiskBadge level={riskLevel} compact={true} /></span>
            </div>
          {:else if item.kind === 'egress'}
            <div class="activity-row" class:high={item.ev.risk === 'high'}>
              <span class="log-time"><span class="log-day">{formatDay(item.at)}</span><span class="log-clock">{formatClock(item.at)}</span></span>
              <span class="activity-kind egress">出站</span>
              <span class="log-summary" title={`${item.ev.actor} · ${item.ev.direction} · ${item.ev.target} · ${item.ev.rule}`}>{item.ev.actor} · {item.ev.direction === 'read' ? '读' : item.ev.direction === 'inspect' ? '检测' : '出口'} · {item.ev.target} · {item.ev.rule}</span>
              <span class="activity-risk">{item.ev.risk === 'high' ? '高危' : item.ev.risk === 'warn' ? '警告' : '信息'}</span>
            </div>
          {:else}
            <div
              class="activity-row clickable"
              class:critical={item.tr.risk === 'critical'}
              class:high={item.tr.risk === 'high'}
              role="button"
              tabindex="0"
              onclick={() => void openChain(item.tr)}
              onkeydown={(e) => { if (e.target !== e.currentTarget) return; if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); void openChain(item.tr); } }}
            >
              <span class="log-time"><span class="log-day">{formatDay(item.at)}</span><span class="log-clock">{formatClock(item.at)}</span></span>
              <span class="activity-kind chain">链路</span>
              <span class="log-summary" title={`${item.tr.actor} · ${item.tr.client} · ${item.tr.flags || '—'}`}>{item.tr.actor} · {item.tr.client} · {item.tr.flags || '—'} · {item.tr.step_count} 步</span>
              <span class="activity-risk">{item.tr.risk === 'critical' ? '临界' : item.tr.risk === 'high' ? '高危' : item.tr.risk === 'warn' ? '警告' : '信息'}</span>
            </div>
          {/if}
        {/each}
      </section>
    {/if}
  {:else if activitySource === 'cloud'}
    <!-- 结果条:左「已选 N 项 + 可单点取消的 chips」,右「共 N 条」。这一行**常驻**。 -->
    <div class="filter-chips">
      {#if activeChips.length}
        <span class="filter-count">已选 {activeChips.length} 项</span>
        {#each activeChips as chip (chip.key)}
          <span class="filter-tag">
            {chip.label}
            <button type="button" aria-label={`取消筛选 ${chip.label}`} onclick={chip.clear}>×</button>
          </span>
        {/each}
      {/if}
      <span class="filter-total">共 {total} 条</span>
    </div>

    {#if loading && logs.length === 0}
      <LoadingState label="正在加载审计日志…" />
    {:else if logs.length === 0}
      <EmptyState
        icon={hasFilter ? 'search' : 'log'}
        title={hasFilter ? '没有匹配的日志' : '暂无审计日志'}
        actionLabel={hasFilter ? '重置筛选' : undefined}
        onAction={hasFilter ? clearFilters : undefined}
      />
    {:else}
      <section class="log-panel" class:busy={loading} class:admin-mode={viewMode === 'admin'}>
        <div class="log-head">
          <span>时间</span>
          <span>操作</span>
          <span>来源</span>
          {#if viewMode === 'admin'}<span>API Key</span>{/if}
          <span>项目</span>
          <span>摘要</span>
          <span>风险</span>
          <span></span>
        </div>
        {#each logs as log (log.id)}
          {@const riskLevel = maxRiskLevel(log.risk_flags)}
          {@const act = humanizeAction(log)}
          <div
            class="log-row"
            class:critical={riskLevel === 'critical'}
            class:high={riskLevel === 'high'}
            role="button"
            tabindex="0"
            onclick={() => openDetail(log)}
            onkeydown={(e) => {
              if (e.target !== e.currentTarget) return;
              if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openDetail(log); }
            }}
          >
            <span class="log-time">
              <span class="log-day">{formatDay(log.created_at)}</span>
              <span class="log-clock">{formatClock(log.created_at)}</span>
            </span>
            <span class="log-action-cell">
              <span class="action-icon"><Icon name={act.icon} size={13} /></span>
              <span class="action-text">{act.text}</span>
              {#if log.result === 'blocked'}
                <span class="blocked-badge" title="被状态机/规则拦截的失败尝试（docs/16 §2）">已拦截</span>
              {/if}
            </span>
            <span>
              <span
                class="request-source-badge"
                class:mcp={log.request_source === 'mcp'}
                class:openapi={log.request_source === 'openapi'}
                class:system={log.request_source === 'system'}
                class:web={log.request_source === 'web' || !log.request_source}
              >{log.request_source || 'web'}</span>
            </span>
            {#if viewMode === 'admin'}
              <span class="apikey-cell">
                {#if log.api_key_id}
                  <code class="key-prefix" class:unresolved={!isKeyResolved(log)} title={log.api_key_id}>{keyLabel(log)}</code>
                {:else}
                  <span class="dash">—</span>
                {/if}
              </span>
            {/if}
            <span class="log-project-cell" title={log.project_name ?? ''}>{log.project_name ?? '—'}</span>
            <span class="log-summary" title={humanizeSummary(log)}>{humanizeSummary(log)}</span>
            <span class="risk-cell"><RiskBadge level={riskLevel} compact={true} /></span>
            <span class="row-action-cell">
              {#if log.review_status === 'corrected'}
                <span class="reverted-mark" title="已被人工纠偏（撤回）"><Icon name="undo" size={12} />已纠偏</span>
              {:else if revertAvailable(log)}
                <button
                  type="button"
                  class="btn-sm icon-btn revert-btn"
                  title="人工纠偏：撤回此操作"
                  aria-label="人工纠偏：撤回此操作"
                  onclick={(e) => { e.stopPropagation(); openReview(log); }}
                ><Icon name="undo" size={14} /></button>
              {/if}
            </span>
          </div>
        {/each}
      </section>

      <Pager page={currentPage} hasMore={hasMore} {loading} onpage={(p) => void loadList(p)} />
    {/if}
  {:else if activitySource === 'egress'}
    {#if !enterprise}
      <EnterpriseGate title="Agent 出站审计" />
    {:else if egLoading && !egLoaded}
      <LoadingState label="正在加载 Agent 出站审计…" />
    {:else if egEvents.length === 0}
      <EmptyState icon="log" title="暂无出站事件" />
    {:else}
      <div class="egress-list">
        {#each egEvents as ev (ev.id)}
          <div class="egress-row" class:risk-high={ev.risk === 'high'}>
            <span class="eg-time">{new Date(ev.occurred_at).toLocaleString('zh-CN')}</span>
            <span class="eg-risk">{ev.risk === 'high' ? '高危' : ev.risk === 'warn' ? '警告' : '信息'}</span>
            <span class="eg-actor">{ev.actor}</span>
            <span class="eg-dir">{ev.direction === 'read' ? '读' : ev.direction === 'inspect' ? '检测' : '出口'}</span>
            <span class="eg-target" title={ev.target}>{ev.target}</span>
            <span class="eg-rule">{ev.rule}</span>
          </div>
        {/each}
      </div>
    {/if}
  {:else}
    <!-- activitySource === 'chain' -->
    {#if !enterprise}
      <EnterpriseGate title="Agent 执行链路" />
    {:else if chainLoading && !chainLoaded}
      <LoadingState label="正在加载执行链路…" />
    {:else if chainTraces.length === 0}
      <EmptyState icon="log" title="暂无执行链路" />
    {:else}
      <div class="chain-list">
        {#each chainTraces as t (t.id)}
          <button class="chain-row" class:risk-critical={t.risk === 'critical'} class:risk-high={t.risk === 'high'} onclick={() => void openChain(t)}>
            <span class="eg-time">{new Date(t.started_at).toLocaleString('zh-CN')}</span>
            <span class="eg-risk">{t.risk === 'critical' ? '临界' : t.risk === 'high' ? '高危' : t.risk === 'warn' ? '警告' : '信息'}</span>
            <span class="eg-actor">{t.actor}</span>
            <span class="eg-dir">{t.client}</span>
            <span class="eg-rule">{t.flags || '—'}</span>
            <span class="chain-steps">{t.step_count} 步</span>
          </button>
        {/each}
      </div>
    {/if}
  {/if}
{:else if activeTab === 'risk'}
  <!-- 风险视图：H 系列静态定级 + A 系列时序异常判定均为企业版能力，社区版整块走购买门 -->
  {#if !auditRisk}
    <EnterpriseGate title="审计风险与异常检测" />
  {:else}
    {#if viewMode === 'admin'}
    <!-- 处置台：按 Key + Agent 类型聚合，管理者可直接撤销（企业版专属） -->
    {#if !enterprise}
      <EnterpriseGate title="Agent 风险处置台" />
    {:else}
    {@const risky = keyRisks.filter((r) => r.level !== 'info')}
    {@const keyCount = new Set(keyRisks.map((r) => r.key_id).filter(Boolean)).size}
    <div class="dispose-summary">
      {#if risky.length}
        近 7 天 <strong>{risky.length}</strong> 组 Agent 命中风险，涉及 <strong>{keyCount}</strong> 把 Key，其中 <strong>{keyRisks.filter((r) => r.level === 'critical').length}</strong> 组建议立即撤销
      {:else}
        近 7 天无 Agent 命中风险
      {/if}
    </div>

    {#if keyRisksLoading && keyRisks.length === 0}
      <LoadingState label="正在加载处置台…" />
    {:else if keyRisks.length === 0}
      <EmptyState icon="log" title="暂无 Agent 审计数据" />
    {:else}
      <section class="dispose-panel">
        <div class="dispose-head">
          <span>等级 / 命中原因</span>
          <span>Agent</span>
          <span>Key</span>
          <span>证据</span>
          <span>操作</span>
        </div>
        {#each keyRisks as r (`${r.key_id ?? 'none'}:${r.client}`)}
          <div class="dispose-row" class:revoked={r.key_revoked}>
            <div class="dispose-cell-why">
              <span class="dispose-level" class:lv-critical={r.level === 'critical'} class:lv-high={r.level === 'high'} class:lv-warn={r.level === 'warn'}>
                {r.level === 'critical' ? '临界' : r.level === 'high' ? '高危' : r.level === 'warn' ? '警告' : '正常'}
              </span>
              <div class="dispose-reasons">
                {#if r.reasons.length}
                  {#each r.reasons as reason}<span>{reason}</span>{/each}
                {:else}
                  <span class="muted">未命中风险规则</span>
                {/if}
              </div>
            </div>
            <div class="dispose-cell-agent">
              <span class="dispose-agent-name">{r.owner_name}</span>
              <span class="dispose-agent-meta">{r.client} · {r.trigger}</span>
              <span class="dispose-agent-conn">{r.connection}</span>
            </div>
            <div class="dispose-cell-key">
              <span class="dispose-key-name" title={r.key_name}>{r.key_name}</span>
              <span class="dispose-key-prefix mono">{r.key_prefix}…</span>
              {#if r.key_revoked}<span class="dispose-key-revoked">已撤销</span>{/if}
            </div>
            <div class="dispose-cell-evidence">
              {#if r.evidence.length}
                <button class="btn btn-secondary btn-sm" type="button" onclick={() => void openEvidence(r.evidence[0].run_id)}>查看链路</button>
                <span class="dispose-evidence-count">{r.evidence.length} 条命中</span>
              {:else}
                <span class="muted">—</span>
              {/if}
            </div>
            <div class="dispose-cell-action">
              {#if r.key_id && !r.key_revoked}
                <button class="btn btn-danger btn-sm" type="button" disabled={keyRiskBusy === r.key_id} onclick={() => void revokeKey(r)}>
                  {keyRiskBusy === r.key_id ? '撤销中…' : '撤销 Key'}
                </button>
              {:else}
                <span class="muted">—</span>
              {/if}
            </div>
          </div>
        {/each}
      </section>
    {/if}
    {/if}
  {:else if chainAgents.length}
    <div class="agent-risk-strip">
      {#each chainAgents as a (a.user_id)}
        <span class="agent-risk-chip" class:risk-critical={a.level === 'critical'} class:risk-high={a.level === 'high'}>
          <span class="agent-risk-name">{a.display_name}</span>
          <span class="agent-risk-level">{a.level === 'critical' ? '临界' : a.level === 'high' ? '高危' : a.level === 'warn' ? '警告' : '正常'}</span>
          {#if a.e1}<span class="agent-risk-count">E1×{a.e1}</span>{/if}
          {#if a.e2}<span class="agent-risk-count">E2×{a.e2}</span>{/if}
          {#if a.e3}<span class="agent-risk-count">E3×{a.e3}</span>{/if}
          {#if a.e4}<span class="agent-risk-count">E4×{a.e4}</span>{/if}
          {#if a.denied}<span class="agent-risk-count">拒绝×{a.denied}</span>{/if}
        </span>
      {/each}
    </div>
  {/if}

  <div class="filter-bar">
    <Dropdown
      class="boxed"
      value={anomalyWindow}
      options={windowOptions}
      placeholder="近 24 小时"
      ariaLabel="选择回看窗口"
      onselect={(v) => { anomalyWindow = v as typeof anomalyWindow; void loadAnomalyTab(); }}
    />
  </div>

  <div class="filter-chips">
    <span class="filter-total">本窗口 {anomalyTabEvents.length} 条 · 每类规则最多 100 条</span>
  </div>

  {#if anomalyTabLoading && anomalyTabEvents.length === 0}
    <LoadingState label="正在加载异常事件…" />
  {:else if anomalyTabEvents.length === 0}
    <EmptyState icon="log" title="窗口内暂无异常事件" />
  {:else}
    <section class="anomaly-panel" class:busy={anomalyTabLoading}>
      <div class="anomaly-head">
        <span>等级 / 规则</span>
        <span>摘要</span>
        <span>时间窗口 · 次数</span>
        <span></span>
      </div>
      {#each anomalyTabEvents as ev (`${ev.rule}:${ev.window_end}:${ev.task_id ?? ev.target_id ?? ev.api_key_id ?? ''}`)}
        {@const evKey = `${ev.rule}:${ev.window_end}:${ev.task_id ?? ev.target_id ?? ev.api_key_id ?? ''}`}
        <div class="anomaly-row" class:focused={focusedAnomalyKeys.includes(evKey)} class:dimmed={anomalyFocusActive && !focusedAnomalyKeys.includes(evKey)} bind:this={anomalyRowEls[evKey]}>
          <span class="anomaly-cell-rule">
            <RiskBadge level={ev.level} />
            <span class="rule-chip">{ev.rule} · {RULE_LABELS[ev.rule] ?? ev.rule}</span>
          </span>
          <span class="anomaly-cell-summary" title={ev.summary}>{ev.summary}</span>
          <span class="anomaly-cell-meta mono">{formatDay(ev.window_end)} {formatClock(ev.window_start)}–{formatClock(ev.window_end)} · {ev.event_count} 次</span>
          <span class="anomaly-cell-action">
            {#if viewMode !== 'member'}
              <button class="btn btn-secondary btn-sm" type="button" onclick={() => viewLogsFor(ev)}>查看关联日志</button>
            {/if}
            {#if viewMode === 'admin'}
              <button class="btn btn-secondary btn-sm" type="button" onclick={() => viewRule(ev.rule)}>查看规则</button>
            {/if}
          </span>
        </div>
      {/each}
    </section>
  {/if}
  {/if}
{:else if activeTab === 'rules'}
  <!-- 规则目录：A 系列时序异常 + H 系列静态风险 + E 系列执行链路 -->
  <div class="rules-tab">
    {#each [{ title: 'A 系列 · 时序异常', items: A_RULES }, { title: 'H 系列 · 静态风险', items: H_RULES }, { title: 'E 系列 · Agent 执行链路', items: E_RULES }] as group (group.title)}
      <section class="rules-group">
        <div class="rules-group-title">{group.title}</div>
        <div class="rules-list">
          {#each group.items as item (item.rule)}
            {@const ignores = ruleIgnoresBy(item.rule)}
            {@const globalIgnored = ignores.some((g) => g.global)}
            {@const projectIgnores = ignores.filter((g) => !g.global)}
          <div class="rule-row" class:focused={rulesFocusRule === item.rule} bind:this={ruleRowEls[item.rule]}>
            <span class="rule-cell-rule"><RiskBadge level={item.level} /><code>{item.rule}</code></span>
            <span class="rule-cell-main">
              <span class="rule-name">{item.name}</span>
              <span class="rule-desc">{item.desc}</span>
            </span>
            <span class="rule-cell-status">
              {#if globalIgnored}
                <span class="rule-ignored-badge global">全局忽略</span>
              {:else if projectIgnores.length}
                <span class="rule-ignored-badge">已忽略 {projectIgnores.length} 个项目</span>
              {:else}
                <span class="rule-active-badge">启用中</span>
              {/if}
            </span>
            <span class="rule-cell-actions">
              {#if canManageRules}
                {#if globalIgnored}
                  <button class="btn btn-secondary btn-sm" type="button" disabled={ignoreBusy !== ''} onclick={() => void unignore(ignores.find((g) => g.global)!.id, item.rule)}>{ignoreBusy === ignores.find((g) => g.global)!.id ? '…' : '恢复全局'}</button>
                {:else}
                  <button class="btn btn-secondary btn-sm" type="button" disabled={ignoreBusy !== '' || !isSuperAdmin} title={isSuperAdmin ? '' : '全局忽略仅超管可用'} onclick={() => void ignoreRuleGlobal(item)}>{ignoreBusy === `g:${item.rule}` ? '…' : '全局忽略'}</button>
                {/if}
                <Dropdown
                  class="boxed small rules-proj"
                  value={ruleProjSel[item.rule] ?? ''}
                  options={projectIgnoreOptions}
                  placeholder="选项目…"
                  ariaLabel={`选择忽略规则 ${item.rule} 的项目`}
                  onselect={(v) => (ruleProjSel[item.rule] = v)}
                />
                {#if projectIgnores.some((g) => g.project_id === ruleProjSel[item.rule])}
                  <button class="btn btn-secondary btn-sm" type="button" disabled={ignoreBusy !== ''} onclick={() => void toggleRuleProjectId(item)}>取消该项目忽略</button>
                {:else}
                  <button class="btn btn-secondary btn-sm" type="button" disabled={ignoreBusy !== '' || !ruleProjSel[item.rule]} onclick={() => void toggleRuleProjectId(item)}>忽略于该项目</button>
                {/if}
              {/if}
            </span>
          </div>
          {#if projectIgnores.length}
            <div class="rule-projects">
              {#each projectIgnores as pg (pg.id)}
                <span class="rule-proj-chip" title={`忽略原因：${pg.reason ?? '—'}${pg.project_name ? '' : ` · 项目 ${pg.project_id}`}`}>
                  {pg.project_name ?? '未知项目'}
                  <button type="button" class="rule-proj-remove" aria-label={`恢复项目 ${pg.project_name ?? '未知项目'} 的忽略`} disabled={ignoreBusy !== ''} onclick={() => void unignore(pg.id, item.rule)}>×</button>
                </span>
              {/each}
            </div>
          {/if}
          {/each}
        </div>
      </section>
    {/each}
  </div>
{/if}
{/if}

<AuditDetailModal open={detailOpen} log={activeLog} onClose={() => { detailOpen = false; }} />
<ReviewLogModal open={reviewOpen} log={reviewTarget} onClose={() => { reviewOpen = false; }} onReverted={markReverted} />

<!-- 执行链路详情：步骤时间线（docs/07 P2） -->
{#if chainDetail}
  <div class="modal-mask" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) chainDetail = null; }}>
    <div class="chain-modal" role="dialog" aria-modal="true" aria-label="执行链路详情">
      <div class="chain-modal-head">
        <strong>执行链路 · {chainDetail.actor}</strong>
        <button class="btn btn-ghost btn-sm" onclick={() => (chainDetail = null)}>关闭</button>
      </div>
      <p class="rules-intro">
        run {chainDetail.run_id} · {chainDetail.client} · {chainDetail.started_at}
        {#if chainDetail.flags}<br />命中规则：{chainDetail.flags}{/if}
      </p>
      <div class="chain-timeline">
        {#each ((chainDetail.trace as { steps?: Array<{ seq: number; at: string; kind: string; target: string; risk: string; rule?: string }> } | null)?.steps ?? []) as s (s.seq)}
          <div class="chain-step" class:step-high={s.risk === 'high'}>
            <span class="step-seq">{s.seq}</span>
            <span class="step-kind">{s.kind}</span>
            <span class="step-target" title={redactStep(s.target)}>{redactStep(s.target)}</span>
            <span class="step-risk">{s.risk}</span>
          </div>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  /* 项目下拉比其它筛选项宽一档:选项是「项目名 (KEY)」,200px 会把名字截得只剩开头。
     只放宽上限,仍然远不到全局注释里说的「拉成一条长条」。
     ⚠️ 触发框的类(dd-trigger / boxed / project-filter)长在 Dropdown 组件里,本页 <style>
     看不见它们 —— 必须用 :global() 包住,否则 Svelte 会当成未使用选择器**整条剪掉**
     (实测报 css_unused_selector)。
     特异性:编译后是 .filter-bar.svelte-xxx .dd-trigger.boxed.project-filter = (0,5,0),
     压过 components.css 的 `.filter-bar > button.dd-trigger.boxed` = (0,3,1)。 */
  .filter-bar :global(.dd-trigger.boxed.project-filter) { max-width: 240px; }

  /* —— 统计卡网格: 默认 3 列 (非超管),超管时 4 列 (第 4 张审计完整性) —— */
  .stats-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 14px;
    margin-bottom: 18px;
  }
  .stats-grid.has-integrity { grid-template-columns: repeat(4, 1fr); }
  @media (max-width: 768px) { .stats-grid, .stats-grid.has-integrity { grid-template-columns: 1fr 1fr; } }
  @media (max-width: 480px) { .stats-grid, .stats-grid.has-integrity { grid-template-columns: 1fr; } }

  .stats-card {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    /* 14px 与全局 .workspace-card 对齐(原来是 12px 14px,和别处的卡片差 2px)。 */
    padding: 14px;
    display: grid;
    gap: 10px;
  }
  .card-head { display: flex; align-items: center; gap: 8px; }
  /* 6px 语义色圆点,替掉原来的大 emoji + 左侧 3px 彩条。
     尺寸和圆角与本文件「异常事件」列表的 .anomaly-dot 完全一致 —— 两处看起来才是同一套东西。
     颜色全部走 token:原来那个 #6236ff 紫不在 tokens.css 里,是硬编码的野生色。 */
  .card-dot { flex: none; display: inline-block; width: 6px; height: 6px; border-radius: 999px; background: var(--color-text-muted); }
  .card-dot.danger  { background: var(--color-danger); }
  .card-dot.warning { background: var(--color-warning); }
  .card-dot.primary { background: var(--color-primary); }
  .card-dot.success { background: var(--color-success); }
  .card-title { font-size: 12px; font-weight: 600; color: var(--color-text-secondary); letter-spacing: 0.02em; }
  .card-value { font-size: 20px; font-weight: 600; color: var(--color-text); font-variant-numeric: tabular-nums; }
  .card-value.warn { color: var(--color-warning); }
  .card-value.danger { color: var(--color-danger); }
  .card-sub { font-size: 11px; color: var(--color-text-muted); margin-top: 2px; }
  .card-empty {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    color: var(--color-text-muted);
    padding: 4px 0;
  }
  .card-empty :global(svg) { opacity: 0.55; }

  .card-list { list-style: none; padding: 0; margin: 0; display: grid; gap: 4px; }
  .card-list li {
    display: flex; justify-content: space-between; align-items: baseline;
    gap: 10px; font-size: 12px; padding: 2px 0;
  }
  .mono { font-family: var(--font-mono); }
  .sep { color: var(--color-text-muted); margin: 0 2px; }

  /* 项目名是「名字」不是 key:不再套 mono 体,也不再让 JS 硬切 16 字,
     改成 CSS 省略号。⚠️ min-width:0 不能省 —— flex 子项默认 min-width:auto,
     少了它 overflow:hidden 不生效,长名字照样把卡片撑破。 */
  .project-name {
    color: var(--color-text); font-weight: 500;
    min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .project-count { color: var(--color-text-muted); font-variant-numeric: tabular-nums; flex-shrink: 0; }

  .agent-id { color: var(--color-text); font-size: 11px; }
  .agent-count { color: var(--color-primary-strong); font-variant-numeric: tabular-nums; flex-shrink: 0; }

  .card-meta { margin-left: auto; font-size: 11px; color: var(--color-text-muted); font-variant-numeric: tabular-nums; }
  .crit-count { color: var(--color-danger); font-weight: 600; }

  .anomaly-summary {
    display: inline-flex; align-items: center; gap: 6px; min-width: 0;
    color: var(--color-text); font-size: 12px;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .anomaly-dot { flex: none; display: inline-block; width: 6px; height: 6px; border-radius: 999px; background: var(--color-text-muted); }
  .anomaly-dot.crit { background: #eb5757; }
  .anomaly-dot.high { background: #e06c4f; }
  .anomaly-dot.med  { background: #ddd34f; }
  .anomaly-time { color: var(--color-text-muted); font-size: 11px; flex-shrink: 0; }

  .card-more {
    margin-left: auto; padding: 0;
    font-size: 11px; color: var(--color-primary-strong);
    background: none; border: none; cursor: pointer;
  }
  .card-more:hover { text-decoration: underline; }

  /* —— 异常事件 tab 面板 —— */
  .anomaly-panel {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    overflow-x: auto;
    transition: opacity var(--transition-fast);
  }
  .anomaly-panel.busy { opacity: 0.55; }
  .anomaly-head,
  .anomaly-row {
    display: grid;
    grid-template-columns: 170px minmax(0, 1fr) 190px 230px;
    gap: 12px;
    align-items: center;
    padding: 10px 14px;
    min-width: 860px;
  }
  .anomaly-head {
    font-size: 12px;
    color: var(--color-text-muted);
    border-bottom: 1px solid var(--color-border);
  }
  .anomaly-row { border-top: 1px solid var(--color-border-weak); font-size: 13px; }
  .anomaly-row:first-of-type { border-top: 0; }
  .anomaly-row.dimmed { opacity: 0.45; }
  .anomaly-row.focused {
    background: color-mix(in srgb, var(--color-primary) 10%, transparent);
    box-shadow: inset 3px 0 0 var(--color-primary);
  }
  .anomaly-cell-rule { display: flex; align-items: center; gap: 8px; min-width: 0; white-space: nowrap; }
  .rule-chip { font-size: 11px; color: var(--color-text-secondary); }
  .anomaly-cell-summary {
    min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
    color: var(--color-text);
  }
  .anomaly-cell-meta { font-size: 11px; color: var(--color-text-muted); white-space: nowrap; }
  .anomaly-cell-action { display: flex; justify-content: flex-end; gap: 6px; flex-wrap: nowrap; }

  /* —— 日志面板 —— */
  .log-panel {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    overflow-x: auto;
    transition: opacity var(--transition-fast);
  }
  .log-panel.busy { opacity: 0.55; }

  /* 列顺序:时间 · 操作 · 来源 · [API Key] · 项目 · 摘要 · 风险
     2026-10-02 按「摘要句里是不是已经有了」收敛过一次列数。
     后端 build_human_summary 拼出来的摘要是一整句人话:
       👤 张三 把状态从「待办」改为「进行中」 PROJ-123 "修复登录"
       🤖 claude 更新了任务 PROJ-123 "修复登录"
     「谁 + 做了什么 + 对哪个目标」三样都在里面。于是:
       · 操作人列 —— 摘要开头就是「👤 张三」,删;
       · Agent 列 —— mcp/openapi 的摘要开头就是「🤖 claude」,删;
       · 目标列   —— 摘要结尾就是 task_key + 标题,删;而且非 task 的行
                     humanizeTarget 只能吐出 `wiki/0198e2c1-…` 这种 UUID 片段,本来也没法看。
     留下的 6 列(admin 7 列)各自携带**摘要句里没有**的信息,互不重复:
     时间 / 操作类别 / 渠道 / 哪个 key / 哪个项目 / 风险等级。
     摘要因此从「被挤到只剩 100px 的边角料」变成最宽的一列,这才是它该在的位置。

     ⚠️ white-space: nowrap 定在行上:一行里任何一格都不允许换行 ——
     换行会撑高行高、一屏少看几条,相邻行的对齐也会跟着乱。长内容一律走省略号 + title。 */
  .log-head,
  .log-row {
    display: grid;
    grid-template-columns: 116px 170px 76px 130px minmax(0, 1fr) 60px 64px;
    gap: 12px;
    align-items: center;
    padding: 9px 14px;
    min-width: 924px;
    white-space: nowrap;
  }
  .log-panel.admin-mode .log-head,
  .log-panel.admin-mode .log-row {
    grid-template-columns: 116px 170px 76px 116px 130px minmax(0, 1fr) 60px 64px;
    min-width: 1054px;
  }
  /* ⚠️ 这 3px 透明左右边框是**照抄行那条规则的** —— 行用它当风险色条的占位
     (风险等级会给左右边框上色),表头没有,于是表头内容整体比行内容左移 3px。
     写成「同样的边框」而不是「padding 加 3px」,是为了让两边几何**共用同一个来源**:
     以后谁改了边框宽度,表头跟着一起对,不会留下一个 14+3=17 的魔数。 */
  .log-head {
    font-size: 12px;
    color: var(--color-text-muted);
    border-bottom: 1px solid var(--color-border);
    border-left: 3px solid transparent;
    border-right: 3px solid transparent;
  }
  .log-row {
    font-size: 13px;
    color: var(--color-text);
    border-top: 1px solid var(--color-border-weak);
    transition: background-color var(--transition-fast);
    width: 100%;
    text-align: left;
    background: transparent;
    border-left: 3px solid transparent;
    border-right: 3px solid transparent;
  }
  .log-row:first-of-type { border-top: 0; }
  .log-row:hover { background: var(--color-hover); cursor: pointer; }
  .log-row.critical { border-left-color: var(--color-danger); background: rgba(235, 87, 87, 0.06); }
  .log-row.high     { border-left-color: var(--color-warning); background: rgba(224, 108, 79, 0.05); }

  .log-time { display: grid; gap: 1px; }
  .log-day { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-secondary); }
  .log-clock { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-muted); }

  .log-action-cell { display: flex; align-items: center; gap: 5px; min-width: 0; font-size: 12px; }
  .action-icon { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .action-text { color: var(--color-text-secondary); font-weight: 500; flex: none; }
  .blocked-badge {
    flex: none;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--color-danger) 14%, transparent);
    color: var(--color-danger);
    font-size: 11px;
    font-weight: 500;
    white-space: nowrap;
  }

  .request-source-badge {
    display: inline-block;
    padding: 1px 6px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    font-family: var(--font-mono);
    font-size: 11px;
    text-transform: lowercase;
    white-space: nowrap;
  }
  .request-source-badge.mcp     { background: var(--color-primary-soft);            color: var(--color-primary-strong);  border-color: transparent; }
  .request-source-badge.openapi { background: rgba(224, 108, 79, 0.16);             color: var(--color-warning);         border-color: transparent; }
  .request-source-badge.system  { background: rgba(91, 185, 139, 0.16);              color: var(--color-success);         border-color: transparent; }
  .request-source-badge.web     { background: var(--color-surface-sunken);           color: var(--color-text-muted);       border-color: var(--color-border-weak); font-size: 10px; padding: 1px 5px; }

  .apikey-cell { min-width: 0; }
  .key-prefix { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-secondary); }
  /* resolve 不出真前缀时只剩 UUID 尾部 6 位,用弱化色标出「这不是给人读的前缀」。 */
  .key-prefix.unresolved { color: var(--color-text-muted); }

  .log-project-cell {
    font-size: 12px; color: var(--color-text-secondary); min-width: 0;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }

  .dash { color: var(--color-text-muted); font-size: 12px; }
  .log-summary { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .risk-cell { display: flex; justify-content: flex-end; }

  /* —— 行尾操作列：人工纠偏 —— */
  .row-action-cell { display: flex; justify-content: flex-end; align-items: center; }
  /* 全局 .btn-sm.icon-btn 只给了尺寸，颜色/hover 在这里补（与 wiki 目录行 .icon-btn 同一套灰底 hover,
     hover 变 danger 呼应「撤回」的破坏性）。 */
  .revert-btn {
    border: none; background: transparent; cursor: pointer;
    color: var(--color-text-muted); border-radius: var(--radius-sm);
    display: inline-flex; align-items: center; justify-content: center;
    transition: all var(--transition-fast);
  }
  .revert-btn:hover { background: rgba(235, 87, 87, 0.08); color: var(--color-danger); }
  .revert-btn:focus-visible { outline: 2px solid var(--color-primary); }
  .reverted-mark {
    display: inline-flex; align-items: center; gap: 3px;
    font-size: 11px; color: var(--color-success);
    white-space: nowrap;
  }
  /* 行已从 <button> 换成 div[role=button],补键盘 focus 态（原 button 靠浏览器默认）。 */
  .log-row:focus-visible { outline: 2px solid var(--color-primary); outline-offset: -2px; }

  /* —— 规则目录 tab（A + H + E 全量展示与管理） —— */
  /* 活动视图统一时间线（云端 / 出站 / 链路 合并） */
  .activity-panel { background: var(--color-surface); border: 1px solid var(--color-border); border-radius: var(--radius-md); overflow-x: auto; }
  .activity-row {
    display: grid; grid-template-columns: 116px 56px minmax(0, 1fr) 64px;
    gap: 12px; align-items: center; padding: 9px 14px; font-size: 13px;
    border-top: 1px solid var(--color-border-weak); white-space: nowrap;
    border-left: 3px solid transparent; border-right: 3px solid transparent;
  }
  .activity-row:first-of-type { border-top: 0; }
  .activity-row.clickable { cursor: pointer; }
  .activity-row.clickable:hover { background: var(--color-hover); }
  .activity-row.clickable:focus-visible { outline: 2px solid var(--color-primary); outline-offset: -2px; }
  .activity-row.critical { border-left-color: var(--color-danger); background: rgba(235, 87, 87, 0.06); }
  .activity-row.high { border-left-color: var(--color-warning); background: rgba(224, 108, 79, 0.05); }
  .activity-kind {
    display: inline-block; justify-self: start; padding: 1px 6px; border-radius: var(--radius-sm);
    font-size: 11px; color: var(--color-text-secondary); background: var(--color-surface-sunken);
  }
  .activity-kind.egress { background: rgba(224, 108, 79, 0.16); color: var(--color-warning); }
  .activity-kind.chain { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .activity-risk { text-align: right; font-size: 12px; color: var(--color-text-secondary); }

  /* Agent 出站审计（活动视图 · 出站来源） */
  .egress-list { display: grid; gap: 2px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); overflow: hidden; }
  .egress-row {
    display: grid; grid-template-columns: 150px 52px 90px 44px minmax(120px, 1fr) 150px;
    gap: 8px; align-items: center; padding: 8px 12px; font-size: 12px;
    background: var(--color-surface); border-bottom: 1px solid var(--color-border-weak);
  }
  .egress-row:last-child { border-bottom: none; }
  .egress-row.risk-high { background: rgba(220, 38, 38, 0.06); }
  .eg-time { color: var(--color-text-muted); }
  .eg-risk { color: var(--color-text-secondary); }
  .risk-high .eg-risk { color: var(--color-danger); font-weight: 600; }
  .eg-actor, .eg-dir, .eg-rule { color: var(--color-text-secondary); }
  .eg-target { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); }

  /* Agent 级风险汇总条（执行链路 tab 顶部） */
  .agent-risk-strip { display: flex; flex-wrap: wrap; gap: 6px; }
  .agent-risk-chip {
    display: inline-flex; align-items: center; gap: 6px; padding: 4px 10px;
    font-size: 12px; border-radius: var(--radius-md);
    background: var(--color-surface-sunken); color: var(--color-text-secondary);
  }
  .agent-risk-chip.risk-critical { background: rgba(220, 38, 38, 0.10); color: var(--color-danger); }
  .agent-risk-chip.risk-high { background: rgba(220, 38, 38, 0.06); }
  .agent-risk-name { font-weight: 500; }
  .agent-risk-level { opacity: 0.8; }
  .agent-risk-count { opacity: 0.8; font-family: var(--font-mono); }

  /* 处置台（管理者：风险 → Key → 撤销） */
  .dispose-summary {
    padding: 10px 14px; margin-bottom: 12px; border-radius: var(--radius-md);
    background: var(--color-surface-sunken); color: var(--color-text-secondary); font-size: 13px;
  }
  .dispose-summary strong { color: var(--color-text-primary); font-weight: 500; }
  .dispose-panel {
    background: var(--color-surface); border: 1px solid var(--color-border);
    border-radius: var(--radius-md); overflow-x: auto;
  }
  .dispose-head, .dispose-row {
    display: grid;
    grid-template-columns: minmax(200px, 1.4fr) minmax(150px, 1fr) minmax(130px, 0.9fr) 100px 100px;
    gap: 12px; align-items: center; padding: 10px 14px;
  }
  .dispose-head {
    font-size: 12px; color: var(--color-text-muted); border-bottom: 1px solid var(--color-border);
  }
  .dispose-row { border-bottom: 1px solid var(--color-border-weak); font-size: 12px; }
  .dispose-row:last-child { border-bottom: none; }
  .dispose-row.revoked { opacity: 0.55; }
  .dispose-cell-why { display: flex; flex-direction: column; gap: 5px; min-width: 0; }
  .dispose-level { align-self: flex-start; font-size: 11px; padding: 2px 8px; border-radius: 999px; background: var(--color-surface-sunken); color: var(--color-text-secondary); }
  .dispose-level.lv-critical { background: rgba(220, 38, 38, 0.12); color: var(--color-danger); }
  .dispose-level.lv-high { background: rgba(220, 38, 38, 0.07); color: var(--color-danger); }
  .dispose-level.lv-warn { background: rgba(234, 179, 8, 0.12); color: var(--color-warning); }
  .dispose-reasons { display: flex; flex-direction: column; gap: 2px; color: var(--color-text-secondary); }
  .dispose-reasons span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dispose-cell-agent { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .dispose-agent-name { font-weight: 500; color: var(--color-text-primary); }
  .dispose-agent-meta { color: var(--color-text-secondary); font-family: var(--font-mono); font-size: 11px; }
  .dispose-agent-conn { color: var(--color-text-muted); font-size: 11px; }
  .dispose-cell-key { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .dispose-key-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 500; }
  .dispose-key-prefix { color: var(--color-text-muted); font-size: 11px; }
  .dispose-key-revoked { color: var(--color-danger); font-size: 11px; }
  .dispose-cell-evidence { display: flex; flex-direction: column; gap: 4px; align-items: flex-start; }
  .dispose-evidence-count { color: var(--color-text-muted); font-size: 11px; }
  .dispose-cell-action { display: flex; }
  .muted { color: var(--color-text-muted); }

  /* 执行链路 tab（docs/07 P2） */
  .chain-list { display: grid; gap: 2px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); overflow: hidden; }
  .chain-row {
    display: grid; grid-template-columns: 150px 52px 80px 110px 1fr 50px;
    gap: 8px; align-items: center; padding: 8px 12px; font-size: 12px; text-align: left;
    background: var(--color-surface); border: none; border-bottom: 1px solid var(--color-border-weak); cursor: pointer;
  }
  .chain-row:last-child { border-bottom: none; }
  .chain-row:hover { background: var(--color-surface-hover); }
  .chain-row.risk-critical { background: rgba(220, 38, 38, 0.10); }
  .chain-row.risk-high { background: rgba(220, 38, 38, 0.06); }
  .chain-steps { color: var(--color-text-muted); text-align: right; }
  .modal-mask { position: fixed; inset: 0; background: rgba(0,0,0,0.45); display: grid; place-items: center; z-index: 100; }
  .chain-modal { background: var(--color-surface); border-radius: var(--radius-lg); padding: 20px; width: min(760px, 92vw); max-height: 80vh; overflow: auto; }
  .chain-modal-head { display: flex; justify-content: space-between; align-items: center; margin-bottom: 10px; }
  .chain-timeline { display: grid; gap: 3px; margin-top: 12px; }
  .chain-step { display: grid; grid-template-columns: 30px 110px 1fr 54px; gap: 8px; align-items: center; padding: 7px 10px; font-size: 12px; background: var(--color-surface-sunken); border-radius: var(--radius-md); }
  .chain-step.step-high { background: rgba(220, 38, 38, 0.08); }
  .step-seq { color: var(--color-text-muted); }
  .step-kind { color: var(--color-text-secondary); }
  .step-target { font-family: var(--font-mono); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .step-risk { text-align: right; color: var(--color-text-muted); }

  .rules-tab { display: grid; gap: 20px; }
  .rules-intro { margin: 0; color: var(--color-text-muted); font-size: 13px; }
  .rules-group { display: grid; gap: 6px; }
  .rules-group-title { font-size: 12px; font-weight: 500; color: var(--color-text-muted); letter-spacing: 0.04em; }
  .rules-list {
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    overflow: hidden;
  }
  .rule-row {
    display: grid;
    grid-template-columns: 110px minmax(0, 1fr) 150px auto;
    gap: 12px;
    align-items: center;
    padding: 8px 14px;
    border-top: 1px solid var(--color-border-weak);
    font-size: 13px;
  }
  .rule-row:first-child { border-top: 0; }
  .rule-row.focused {
    background: color-mix(in srgb, var(--color-primary) 8%, transparent);
    box-shadow: inset 3px 0 0 var(--color-primary);
  }
  .rule-cell-rule { display: flex; align-items: center; gap: 8px; white-space: nowrap; }
  .rule-cell-rule code { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-secondary); }
  .rule-cell-main { min-width: 0; display: grid; gap: 2px; }
  .rule-name { font-weight: 500; color: var(--color-text); }
  .rule-desc { font-size: 12px; color: var(--color-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .rule-cell-status { white-space: nowrap; }
  .rule-active-badge, .rule-ignored-badge { display: inline-flex; font-size: 11px; padding: 1px 8px; border-radius: 999px; font-weight: 500; }
  .rule-active-badge { background: color-mix(in srgb, var(--color-success) 16%, transparent); color: var(--color-success); }
  .rule-ignored-badge { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .rule-ignored-badge.global { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); }
  .rule-cell-actions { display: flex; align-items: center; gap: 6px; justify-content: flex-end; }
  :global(.rules-proj) { min-width: 0; max-width: 160px; }
  .rule-projects { display: flex; flex-wrap: wrap; gap: 6px; padding: 0 14px 10px; }
  .rule-proj-chip {
    display: inline-flex; align-items: center; gap: 6px;
    font-size: 12px; color: var(--color-text-secondary);
    background: var(--color-surface-sunken);
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    padding: 2px 8px;
  }
  .rule-proj-remove {
    border: 0; background: transparent; padding: 0 0 0 2px; line-height: 1;
    color: var(--color-text-muted); font-size: 14px; cursor: pointer;
  }
  .rule-proj-remove:hover { color: var(--color-danger); }
</style>
