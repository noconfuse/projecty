<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { tick } from 'svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import ActionMenu from '$lib/components/ActionMenu.svelte';
  import DependencyPicker from '$lib/components/DependencyPicker.svelte';
  import ParentTaskPicker from '$lib/components/ParentTaskPicker.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import PriorityPill from '$lib/components/PriorityPill.svelte';
  import TaskTypePill from '$lib/components/TaskTypePill.svelte';
  import DatePicker from '$lib/components/DatePicker.svelte';
  import AttachmentPreview, { canPreviewAttachment } from '$lib/components/AttachmentPreview.svelte';
  import Avatar from '$lib/components/Avatar.svelte';
  import LabelPicker from '$lib/components/LabelPicker.svelte';
  import AttachmentField from '$lib/components/AttachmentField.svelte';
  import FileComposer from '$lib/components/FileComposer.svelte';
  import { ApiClientError, isVersionConflict, listAllPages } from '$lib/api/client';
  import { fileExt, formatBytes } from '$lib/format';
  import { confirmDialog, reasonDialog, handoffDialog, parseHandoffFailure } from '$lib/features/ui/dialog.svelte';
  import { askResolution } from '$lib/features/tasks/resolution';
  import { canDeleteTask, canWriteTask, isFlowExempt } from '$lib/features/task-permissions';
  import { listStatuses, listProjectMembers } from '$lib/api/projects';
  import { listMilestones } from '$lib/api/milestones';
  import { listPeriods } from '$lib/api/periods';
  import { listTaskLogs } from '$lib/api/audit';
  import { deleteAttachment, listTaskAttachments, uploadTaskAttachmentResumable, downloadAttachmentSegmented, MAX_ATTACHMENT_BYTES, attachmentUrl } from '$lib/api/attachments';
  import { addDependency, addTaskLabel, copyTask, createComment, createSubtask, deferTask, deleteComment, deleteTask, getSubtasks, getTask, listAllProjectTasks, listComments, listDependencies, listLabels, listProjectDependencies, removeDependency, removeTaskLabel, transitionTask, updateTask } from '$lib/api/tasks';
  import { listProjectFields, listTaskCustomValues, upsertTaskCustomValues } from '$lib/api/custom_fields';
  import { listHandovers, createHandover, deleteHandover } from '$lib/api/handovers';
  import { createWorkLog, listTaskWorkLogs } from '$lib/api/work_logs';
  import { listTaskWikiLinks, addTaskWikiLink, removeTaskWikiLink, listTaskMentions, type TaskWikiLinkView, type DocMentionView } from '$lib/api/wiki-links';
  import { listWikis, type WikiView } from '$lib/api/wikis';
  import DocPreviewModal from '$lib/features/wiki/DocPreviewModal.svelte';
  import type { Attachment, Comment, LabelView, Milestone, OperationLog, Period, Priority, ProjectDependencyEdge, ProjectMember, ProjectStatus, TaskDependencies, TaskView, FieldDefinitionView, TaskFieldValueView, WorkLogView, HandoverView } from '$lib/api/types';
  import MemberPicker from '$lib/features/task-list/MemberPicker.svelte';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { bindReload } from '$lib/features/ui/page-refresh.svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import { taskTypeOptions } from '$lib/features/task-types';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import ChainSteps from '$lib/components/ChainSteps.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';

  type TaskUpdateInput = Parameters<typeof updateTask>[1];
  type ActivityTab = 'all' | 'comments' | 'changes';
  type FeedItem = { kind: 'comment'; time: number; comment: Comment } | { kind: 'change'; time: number; log: OperationLog };

  // 关闭结论（与状态正交，仅 bug 位于完成列时非空；出完成列服务端自动清空）。
  const RESOLUTION_OPTIONS = [
    { value: 'fixed', label: '已修复' },
    { value: 'deferred', label: '暂缓' },
    { value: 'wontfix', label: '不予修复' },
    { value: 'duplicate', label: '重复' },
    { value: 'unreproducible', label: '无法复现' },
  ];
  const resolutionLabel = (value: string | null) => RESOLUTION_OPTIONS.find((option) => option.value === value)?.label ?? value;
  // 结论配色(色点):已修复=成功绿,暂缓=警示橙,不予修复=危险红,重复=主题琥珀,无法复现=评审橄榄。
  const RESOLUTION_COLORS: Record<string, string> = {
    fixed: 'var(--color-success)',
    deferred: 'var(--color-warning)',
    wontfix: 'var(--color-danger)',
    duplicate: 'var(--color-primary)',
    unreproducible: 'var(--color-status-review)'
  };
  const resolutionColor = (value: string | null) => RESOLUTION_COLORS[value ?? ''] ?? 'var(--color-text-muted)';

  const taskKey = $derived(String(page.params.taskKey ?? ''));
  /**
   * 沉浸式（助手端 iframe）：`?embed=1` 时 `(app)/+layout` 已跳过 AppShell（侧边栏 + 顶栏），
   * 这里再藏掉任务页自己的面包屑、拦住会把 iframe 导航走的操作 —— 跟知识库文档页同款。
   */
  const embed = $derived(page.url.searchParams.get('embed') === '1');
  const projectKey = $derived(taskKey.replace(/-\d+$/, ''));
  let task = $state<TaskView | null>(null);
  let comments = $state<Comment[]>([]);
  let commentTotal = $state(0);
  let commentHasMore = $state(false);
  let commentPage = $state(1);
  let attachments = $state<Attachment[]>([]);
  let pending = $state<Attachment[]>([]);
  let commentBody = $state('');
  let subtasks = $state<TaskView[]>([]);
  let statuses = $state<ProjectStatus[]>([]);
  let members = $state<ProjectMember[]>([]);
  let rootTasks = $state<TaskView[]>([]);
  let milestones = $state<Milestone[]>([]);
  let periods = $state<Period[]>([]);
  let labels = $state<LabelView[]>([]);
  let dependencies = $state<TaskDependencies | null>(null);
  // 全项目依赖边:阶段链步骤条(ChainSteps)做链内拓扑分层的输入。
  let projectEdges = $state<ProjectDependencyEdge[]>([]);
  // 自定义字段
  let customFieldDefs = $state<FieldDefinitionView[]>([]);
  let customValues = $state<Record<string, unknown>>({});
  let customFieldBusy = $state(false);
  let projectTasks = $state<TaskView[]>([]);
  let changeLogs = $state<OperationLog[]>([]);
  // 关联文档(docs/15): 任务视角的文档链接列表 + 选择器弹层状态。
  let wikiLinks = $state<TaskWikiLinkView[]>([]);
  // 「正文提到」：文档正文里写了这个任务编号（与上面显式关联是两回事）。
  // ⚠️ 单独拉、不并进上面那个 Promise.all —— 它是锦上添花，失败不该拖垮整页加载。
  let docMentions = $state<DocMentionView[]>([]);
  // 交接单（主任务交付-评审，一轮一张）：轮次列表（新的在前）+ 写操作忙标志。
  let handovers = $state<HandoverView[]>([]);
  let handoverBusy = $state(false);
  /**
   * 「正文提到」里**剔除已在「关联文档」出现过的**：同一篇文档在两个区块各列一次是纯噪音。
   *
   * ⚠️ 典型来源是「任务详情页挂文档」+「同一篇文档的正文里也写了这个任务的 key」：
   * 前者落 `task_wiki_links`（「关联文档」），后者落 `wiki_references(kind='task')`（「正文提到」），
   * 于是两边都命中。
   * ⚠️ 2026-10-09 改口径后，**「@ 里选任务」只产生「正文提到」、不再建 `task_wiki_links`**
   * （见 docs/20 §3.3b）⇒ 这条路不再造成重复；但「任务页挂文档 + 正文也写了 key」仍会。
   * ⚠️ 判据是 `wiki_id`，且把 `inherited`（沿父链继承）的关联一起算 —— 它同样已经列在上面了。
   * （文档页 `loadTaskLinks` 的去重角度不同：那边是「正文已引用就别在底部重复」。）
   */
  const docMentionsOnly = $derived.by(() => {
    const linked = new Set(wikiLinks.map((l) => l.wiki_id));
    return docMentions.filter((m) => !linked.has(m.wiki_id));
  });
  let showWikiPicker = $state(false);
  let wikiPickerKeyword = $state('');
  let projectWikis = $state<WikiView[]>([]);
  let wikiBusy = $state(false);
  // 文档只读预览弹层（DocPreviewModal）：点「关联文档 / 正文提到 / 交接单」的标题默认先进
  // 只读预览（多数时候只想看一眼）；要编辑再从弹层底栏「在知识库打开」（新标签，不丢任务页）。
  let previewDoc = $state<{ id: string; title: string } | null>(null);
  // 工时流水:完成任务时 agent/人自动落账为主,这里的手动入口只是补录(弹窗)。
  // 分页:列表只展示当前已加载页(最新在前),合计用后端 total_hours(不随分页截断)。
  let workLogs = $state<WorkLogView[]>([]);
  let workLogHasMore = $state(false);
  let workLogPage = $state(1);
  let workLogTotalHours = $state('0');
  let wlOpen = $state(false);
  let wlDate = $state(new Date().toISOString().slice(0, 10));
  let wlHours = $state('');
  let wlNote = $state('');
  let wlBusy = $state(false);
  let activityTab = $state<ActivityTab>('all');
  // 标题/描述行内编辑草稿,编辑态才有值。
  let titleDraft = $state('');
  let descDraft = $state('');
  let descEl = $state<HTMLTextAreaElement | null>(null);
  let descFocused = $state(false);
  // 侧栏 ghost 入口展开态。
  let periodEditOpen = $state(false);
  let selectedPeriodIds = $state<string[]>([]);
  let propBusy = $state(false);
  let copying = $state(false);
  let labelBusy = $state(false);
  let dependencyBusy = $state(false);
  let showSubtaskModal = $state(false);
  let subtaskTitle = $state('');
  let subtaskDescription = $state('');
  let subtaskAssigneeId = $state<string | null>(null);
  let subtaskReviewerId = $state<string | null>(null);
  let subtaskType = $state('feature');
  let subtaskStartAt = $state('');
  let subtaskDueAt = $state('');
  // 子任务弹窗的描述输入框内嵌附件(与评论同款 FileComposer):暂存项带稳定 id 供宫格删除反查。
  let subtaskFiles = $state<{ id: string; file: File; previewUrl: string | null }[]>([]);
  // 幂等(docs/21):同一次提交重试复用同一个 client_request_id。
  let subtaskRequestId = $state('');
  let loading = $state(true);
  let submitting = $state(false);
  let reparenting = $state(false);
  let taskFileInput = $state<HTMLInputElement | null>(null);
  // 分片上传任务列表:task/pending 在附件区与评论框显示行内进度,subtask 在弹窗按钮显示总进度。
  type UploadTask = {
    key: string;
    file: File;
    name: string;
    size: number;
    uploadedBytes: number;
    speedBps: number;
    retries: number;
    error: string | null;
    done: boolean;
    cancelled: boolean;
    scope: 'task' | 'pending' | 'subtask';
    controller: AbortController;
  };
  let uploadTasks = $state<UploadTask[]>([]);
  const uploading = $derived(uploadTasks.some((item) => !item.done));
  const subtaskUploadPercent = $derived.by(() => {
    const scoped = uploadTasks.filter((item) => item.scope === 'subtask');
    if (!scoped.length) return null;
    const total = scoped.reduce((sum, item) => sum + item.size, 0);
    const done = scoped.reduce((sum, item) => sum + item.uploadedBytes, 0);
    return total > 0 ? Math.floor((done / total) * 100) : 0;
  });
  // 大文件分段下载进度:按附件 id 记录,仅在下载期间存在。
  const SEGMENTED_DOWNLOAD_THRESHOLD = 8 * 1024 * 1024;
  let downloads = $state<Record<string, { received: number; total: number }>>({});
  // 附件预览模态:图片/Markdown/HTML 在毛玻璃大模态里看,其余仍走新窗口/下载。
  let previewItem = $state<Attachment | null>(null);
  const isSegmentedDownload = (attachment: Attachment) =>
    !isImageAttachment(attachment) && attachment.byte_size > SEGMENTED_DOWNLOAD_THRESHOLD;
  const downloadPercent = (attachment: Attachment) => {
    const progress = downloads[attachment.id];
    return progress && progress.total > 0
      ? Math.min(100, Math.floor((progress.received / progress.total) * 100))
      : 0;
  };
  // 描述 textarea 自动增高:内容变化时贴合内容高度,空时保底一行。
  $effect(() => {
    void descDraft;
    const el = descEl;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.max(34, el.scrollHeight)}px`;
  });
  const statusName = (id: string) => statuses.find((status) => status.id === id)?.name || id.slice(0, 8);
  const isImageAttachment = (attachment: Attachment) => attachment.mime_type.startsWith('image/');
  const isImageFile = (file: File) => file.type.startsWith('image/') || /\.(png|jpe?g|gif|webp)$/i.test(file.name);
  // 附件类型:用于图标(ext-badge)与文件名着色区分,交互样式保持统一。
  type AttachmentKind = 'image' | 'markdown' | 'code' | 'archive' | 'document' | 'text' | 'other';
  const attachmentKind = (item: Attachment): AttachmentKind => {
    if (item.mime_type.startsWith('image/')) return 'image';
    const ext = (item.file_name.includes('.') ? (item.file_name.split('.').pop() ?? '') : '').toLowerCase();
    if (item.mime_type === 'text/html' || ['html', 'htm', 'xhtml'].includes(ext)) return 'markdown';
    if (item.mime_type === 'text/markdown' || ['md', 'markdown', 'mdown'].includes(ext)) return 'markdown';
    if (['js', 'jsx', 'ts', 'tsx', 'py', 'go', 'rs', 'java', 'c', 'cpp', 'h', 'hpp', 'cs', 'rb', 'php', 'sh', 'sql', 'json', 'yaml', 'yml', 'toml', 'xml'].includes(ext)) return 'code';
    if (['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz'].includes(ext)) return 'archive';
    if (['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'log', 'csv', 'oa'].includes(ext)) return 'document';
    if (['txt', 'log', 'csv'].includes(ext)) return 'text';
    return 'other';
  };
  const priorityOptions: { value: Priority; label: string }[] = [
    { value: 'urgent', label: '紧急' },
    { value: 'high', label: '高' },
    { value: 'medium', label: '中' },
    { value: 'low', label: '低' },
    { value: 'none', label: '无' }
  ];
  // datetime-local 的值是本地时区无时区后缀,与 ISO 互转都经 Date 对象走本机时区。
  const isoToLocalInput = (iso: string) => {
    const date = new Date(iso);
    const pad = (value: number) => String(value).padStart(2, '0');
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
  };
  const pad = (value: number) => String(value).padStart(2, '0');
  const fmtTime = (iso: string) => {
    const date = new Date(iso);
    return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
  };
  // 父任务信息:面包屑、归属卡、子任务进度都要用。
  const parentTask = $derived.by(() => {
    const parentId = task?.parent_task_id;
    return parentId ? (rootTasks.find((item) => item.id === parentId) ?? null) : null;
  });
  const currentStatus = $derived(statuses.find((status) => status.id === task?.status_id) ?? null);
  // 阶段链身份:任务打了「链:」标签即属于某条链,标题上方渲染全链步骤条(ChainSteps)。
  const chainLabel = $derived(task?.labels.find((label) => label.name.startsWith('链:')) ?? null);
  const subtaskDone = (item: TaskView) => statuses.find((status) => status.id === item.status_id)?.category === 'done';
  const doneSubtasks = $derived(subtasks.filter(subtaskDone).length);
  // 门②评审增强:交接单区顶部给评审人一条本任务的质量信号——未关闭缺陷数 + 已关闭缺陷的
  // 结论分布(只列非零项)。数据全在 subtasks 里(task_type/resolution/状态),纯前端推导,不加接口。
  const bugSubtasks = $derived(subtasks.filter((item) => item.task_type === 'bug'));
  const openBugCount = $derived(bugSubtasks.filter((item) => !subtaskDone(item)).length);
  const bugResolutionDist = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const item of bugSubtasks) {
      if (subtaskDone(item) && item.resolution) counts.set(item.resolution, (counts.get(item.resolution) ?? 0) + 1);
    }
    return RESOLUTION_OPTIONS.filter((option) => counts.has(option.value)).map((option) => ({ label: option.label, count: counts.get(option.value)! }));
  });
  // 附件区块只展示未挂到评论的任务附件;评论附件在对应评论条目里展示,避免重复。
  const taskAttachments = $derived(attachments.filter((item) => item.comment_id == null));
  const isOverdue = $derived(Boolean(task?.due_at && currentStatus?.category !== 'done' && new Date(task.due_at) < new Date()));
  // 状态流转权限镜像后端规则:管理员豁免;评审人任意;负责人仅限非完成列;其他成员只读。
  const statusControl = $derived.by(() => {
    const me = meStore.current;
    const exempt = isFlowExempt(me, members);
    const isReviewer = task?.reviewer_id != null && task.reviewer_id === me?.id;
    const isAssignee = task?.assignee_id != null && task.assignee_id === me?.id;
    const canChange = Boolean(task) && (exempt || isReviewer || isAssignee);
    const canSetDone = exempt || isReviewer;
    const allowed = canSetDone ? statuses : statuses.filter((status) => status.category !== 'done');
    // 当前状态不在可选集(负责人视角下的已完成)时保留回显项,避免 select 显示空白。
    const current = statuses.find((status) => status.id === task?.status_id) ?? null;
    const options =
      current && !allowed.some((status) => status.id === current.id) ? [...allowed, current] : allowed;
    return { canChange, canSetDone, options: canChange || !current ? options : [current] };
  });
  // 删除权限镜像后端:仅项目管理员(含超管)或任务创建人可删,普通成员不展示删除入口。
  const canDeleteCurrentTask = $derived.by(() => Boolean(task) && canDeleteTask(meStore.current, members, task!));
  // 自定义字段**值**的写入权限镜像后端 `authz::require_task_write`:项目成员(Member)起可写,Viewer 只读。
  // (字段**定义**的增删改门槛更高,是 Manager+,入口在项目设置页,不在本页。)
  const canWriteCustomFields = $derived(canWriteTask(meStore.current, members));
  // 「关联 / 解挂文档」要**任务写权限**（Member+）：后端 `wiki_links/service.rs` 的 `add_link`
  // 与 `remove_link` 都走 `require_task_write` ⇒ 只读用户点下去 403。判据复用唯一出口 `canWriteTask`。
  const canLinkWiki = $derived(canWriteTask(meStore.current, members));
  // 交接单的增删走 `handovers::service::require_project_role(write=true)` ⇒ 与任务写权限同档（Member+）。
  const canWriteHandover = $derived(canWriteTask(meStore.current, members));
  // 活动流:评论与变更记录合并按时间倒序;「全部」隐藏评论日志本体(评论条目已展示,避免重复)。
  const feed = $derived.by(() => {
    const items: FeedItem[] = [
      ...comments.map((comment): FeedItem => ({ kind: 'comment', time: new Date(comment.created_at).getTime(), comment })),
      ...changeLogs
        .filter((log) => activityTab !== 'all' || log.module !== 'comment')
        .map((log): FeedItem => ({ kind: 'change', time: new Date(log.created_at).getTime(), log }))
    ];
    return items.sort((left, right) => right.time - left.time);
  });
  const tabKind = $derived(activityTab === 'comments' ? 'comment' : 'change');
  const visibleFeed = $derived(activityTab === 'all' ? feed : feed.filter((item) => item.kind === tabKind));
  // 活动流折叠:默认展示最近 5 条,超过后出现「展开更多」按钮一次性全量展开。
  const FEED_COLLAPSE_THRESHOLD = 5;
  let feedExpanded = $state(false);
  const collapsedFeed = $derived(feedExpanded ? visibleFeed : visibleFeed.slice(0, FEED_COLLAPSE_THRESHOLD));
  const feedCollapsed = $derived(visibleFeed.length > FEED_COLLAPSE_THRESHOLD);
  // 助手端「动态」tab 点「写评论」那一行会带 `?comment=<id>` 进来：要定位到**那一条**
  // 评论，不是只把任务页打开（2026-11-09 用户）。落地页 `/agent` 转发时保留 query。
  const focusCommentId = $derived(page.url.searchParams.get('comment') ?? '');
  let highlightedComment = $state('');
  const actorName = (log: OperationLog) => members.find((member) => member.user_id === log.actor_user_id)?.display_name ?? '成员';

  // 任务变更记录：**拉齐全部页**，不是「第 1 页当全部」。
  // ⚠️ 这里以前是 `listTaskLogs(taskKey, 1, 20)` —— 活动流最多只有 20 条变更，
  //   而 tab 徽标渲染的是 `changeLogs.length`，读起来像「这个任务一共改了 20 次」，
  //   而且**没有任何「还有更多」的提示**。
  //   展示层的折叠（FEED_COLLAPSE_THRESHOLD，默认只展开最近 5 条）已经解决了「太多」的问题，
  //   取数层不该再砍一刀。
  const TASK_LOG_PAGE_SIZE = 100;
  async function fetchAllTaskLogs(): Promise<OperationLog[]> {
    return listAllPages((page, pageSize) => listTaskLogs(taskKey, page, pageSize), TASK_LOG_PAGE_SIZE);
  }

  async function load() {
    loading = true;
    try {
      const taskResponse = await getTask(taskKey);
      task = taskResponse.data;
      const [subtaskResponse, statusResponse, commentResponse, attachmentResponse, memberResponse, projectTaskResponse, milestoneResponse, labelResponse, dependencyResponse, logResponse, periodResponse, customDefsResponse, customValuesResponse, workLogResponse, wikiLinkResponse, handoverResponse, projectEdgesResponse] = await Promise.all([
        getSubtasks(taskKey),
        listStatuses(projectKey),
        listComments(taskKey),
        listTaskAttachments(taskKey),
        listProjectMembers(projectKey),
        // 父任务选择器要**全部**根任务:以前是 `listTasks(projectKey, 1, 100)`(第 1 页),
        // 项目任务超过 100 个时下拉会静默缺项。
        listAllProjectTasks(projectKey),
        listMilestones(projectKey),
        listLabels(projectKey),
        listDependencies(taskKey),
        fetchAllTaskLogs(),
        listPeriods(projectKey),
        listProjectFields(projectKey).catch(() => ({ data: [] as FieldDefinitionView[] })),
        listTaskCustomValues(taskKey).catch(() => ({ data: [] as TaskFieldValueView[] })),
        listTaskWorkLogs(taskKey).catch(() => ({ data: { items: [] as WorkLogView[], page: 1, page_size: 30, has_more: false, total: 0, total_hours: '0' } })),
        listTaskWikiLinks(taskKey).catch(() => ({ data: [] as TaskWikiLinkView[] })),
        listHandovers(taskKey).catch(() => ({ data: [] as HandoverView[] })),
        listProjectDependencies(projectKey)
      ]);
      subtasks = subtaskResponse.data;
      statuses = statusResponse.data;
      comments = commentResponse.data.items;
      commentTotal = commentResponse.data.total;
      commentHasMore = commentResponse.data.has_more;
      commentPage = 1;
      attachments = attachmentResponse.data;
      members = memberResponse.data.items;
      projectTasks = projectTaskResponse;
      rootTasks = projectTaskResponse.filter((item) => !item.parent_task_id);
      milestones = milestoneResponse.data.items;
      labels = labelResponse.data;
      dependencies = dependencyResponse.data;
      changeLogs = logResponse;
      periods = periodResponse.data.items;
      customFieldDefs = customDefsResponse.data;
      customValues = Object.fromEntries(customValuesResponse.data.map(v => [v.field_key, v.value]));
      workLogs = workLogResponse.data.items;
      workLogHasMore = workLogResponse.data.has_more;
      workLogPage = 1;
      workLogTotalHours = workLogResponse.data.total_hours ?? '0';
      wikiLinks = wikiLinkResponse.data;
      handovers = handoverResponse.data;
      projectEdges = projectEdgesResponse.data.items;
      void listTaskMentions(taskKey)
        .then((res) => (docMentions = res.data))
        .catch(() => (docMentions = []));
      titleDraft = task?.title ?? '';
      descDraft = task?.description ?? '';
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务加载失败');
    } finally {
      loading = false;
    }
    // 数据到位、loading 落下之后才去找 DOM；异步定位不阻塞整页渲染。
    if (focusCommentId) void revealComment(focusCommentId);
  }

  // 字段改动即时落库并整体刷新任务视图;变更记录随之补拉,让活动流跟上。
  // 每次写都带上读到的 updated_at 作乐观锁条件（docs/21 第 4 层）。
  async function saveField(patch: TaskUpdateInput) {
    if (!task) return;
    propBusy = true;
    try {
      task = (await updateTask(task.task_key, { ...patch, expected_updated_at: task.updated_at })).data;
      void refreshLogs();
    } catch (error) {
      if (isVersionConflict(error)) {
        toast.error('任务已被他人修改，已为你刷新最新数据，请重试');
        await load();
      } else {
        toast.error(error instanceof ApiClientError ? error.message : '任务字段保存失败');
      }
    } finally {
      propBusy = false;
    }
  }

  /** 交接单状态徽章：服务端已算好两个半边填没填，前端不解析正文。 */
  function handoverBadge(item: HandoverView) {
    if (item.outcome === 'approved') return { text: '已评审 · 通过', tone: 'ok' };
    if (item.outcome === 'rejected') return { text: '已评审 · 退回', tone: 'warn' };
    return item.delivery_filled ? { text: '待评审', tone: 'doing' } : { text: '待交付', tone: 'idle' };
  }

  async function createRound() {
    if (!task || handoverBusy) return;
    handoverBusy = true;
    try {
      const created = (await createHandover(task.task_key)).data;
      handovers = [created, ...handovers];
      toast.success(`已新建第 ${created.round_no} 轮交接单，去「交付内容」小节写本次交付`);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '新建交接单失败');
    } finally {
      handoverBusy = false;
    }
  }

  async function removeHandover(item: HandoverView) {
    if (!task || handoverBusy) return;
    if (!(await confirmDialog({ title: '删除交接单', message: `删除第 ${item.round_no} 轮交接单？单据文档会一并删除。`, confirmLabel: '删除', danger: true }))) return;
    handoverBusy = true;
    try {
      await deleteHandover(task.task_key, item.id);
      handovers = handovers.filter((h) => h.id !== item.id);
      toast.success('交接单已删除');
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '删除交接单失败');
    } finally {
      handoverBusy = false;
    }
  }

  async function refreshLogs() {
    try {
      changeLogs = await fetchAllTaskLogs();
    } catch {
      // 活动流刷新失败不打断主流程,下次进入页面自然补齐。
    }
  }

  // 文档选择器候选:本项目文档,排除已关联,按关键字过滤标题。
  const wikiCandidates = $derived.by(() => {
    const linked = new Set(wikiLinks.map((link) => link.wiki_id));
    const keyword = wikiPickerKeyword.trim().toLowerCase();
    return projectWikis.filter(
      (wiki) => !linked.has(wiki.id) && (!keyword || wiki.title.toLowerCase().includes(keyword))
    );
  });

  // 左键单击 = 弹层预览；Cmd/Ctrl/Shift+点击、中键等交给浏览器原生行为（新标签开完整页）。
  function docTitleClick(event: MouseEvent, wikiId: string, title: string) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
    event.preventDefault();
    previewDoc = { id: wikiId, title };
  }

  async function openWikiPicker() {
    if (!task || wikiBusy) return;
    if (!canLinkWiki) {
      toast.error('没有关联文档的权限');
      return;
    }
    wikiBusy = true;
    try {
      projectWikis = (await listWikis('project', task.project_id)).data;
      wikiPickerKeyword = '';
      showWikiPicker = true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '文档列表加载失败');
    } finally {
      wikiBusy = false;
    }
  }

  async function pickWiki(wiki: WikiView) {
    if (!task || wikiBusy) return;
    if (!canLinkWiki) {
      toast.error('没有关联文档的权限');
      return;
    }
    wikiBusy = true;
    try {
      const link = (await addTaskWikiLink(task.task_key, wiki.id)).data;
      if (!wikiLinks.some((item) => item.link_id === link.link_id)) wikiLinks = [...wikiLinks, link];
      showWikiPicker = false;
      void refreshLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '关联文档失败');
    } finally {
      wikiBusy = false;
    }
  }

  async function unlinkWiki(link: TaskWikiLinkView) {
    if (!task || wikiBusy) return;
    if (!canLinkWiki) {
      toast.error('没有解挂文档的权限');
      return;
    }
    wikiBusy = true;
    try {
      await removeTaskWikiLink(task.task_key, link.wiki_id);
      wikiLinks = wikiLinks.filter((item) => item.link_id !== link.link_id);
      void refreshLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '解挂文档失败');
    } finally {
      wikiBusy = false;
    }
  }

  // 周期可选集:非已关闭,外加已关联的(已关闭周期不可新增关联,但可查看/取消既有)。
  const selectablePeriods = $derived.by(() => {
    const current = task;
    if (!current) return [];
    return periods.filter((item) => item.status !== 'closed' || current.periods.some((p) => p.id === item.id));
  });
  const periodStatusText = (status: string) => (status === 'closed' ? '已关闭' : status === 'active' ? '开启中' : '未开启');

  function openPeriodEdit() {
    if (!task) return;
    selectedPeriodIds = task.periods.map((item) => item.id);
    periodEditOpen = true;
  }

  // 周期关联整组替换:提交完整勾选集,空集即清空。
  async function savePeriods() {
    await saveField({ period_ids: selectedPeriodIds });
    periodEditOpen = false;
  }

  // 顺延入口仅主任务开放:存在未顺延且未关闭的关联即可顺延到下一周期。
  const canDefer = $derived.by(() => {
    const current = task;
    if (!current || current.parent_task_id) return false;
    return current.periods.some((item) => !item.deferred_at && item.status !== 'closed');
  });
  let deferBusy = $state(false);

  async function deferCurrent() {
    if (!task || deferBusy) return;
    deferBusy = true;
    try {
      task = (await deferTask(task.task_key)).data;
      subtasks = (await getSubtasks(task.task_key)).data;
      void refreshLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '顺延失败');
    } finally {
      deferBusy = false;
    }
  }

  // ── 交接单校验失败 → 弹窗引导 ──────────────────────────────
  // parseHandoffFailure 从 dialog.svelte.ts 导入(共享)

  async function changeStatusId(statusId: string) {
    if (!task) return;
    if (!statusId || statusId === task.status_id) return;
    // 缺陷落完成列要先定关闭结论，取消则整次流转作废。
    const targetCategory = statuses.find((status) => status.id === statusId)?.category;
    const resolution = await askResolution(task.task_type, targetCategory, task.resolution);
    if (resolution === null) return;
    submitting = true;
    try {
      task = (await transitionTask(task.task_key, statusId, resolution ? { resolution } : undefined, task.updated_at)).data;
      void refreshLogs();
      // 转入完成列会触发服务端自动落账工时,补拉流水。
      void refreshWorkLogs();
    } catch (error) {
      if (isVersionConflict(error)) {
        toast.error('任务已被他人修改，已为你刷新最新数据，请重试');
        await load();
      } else if (error instanceof ApiClientError) {
        const parsed = parseHandoffFailure(error.message);
        if (parsed) {
          // 共享 parseHandoffFailure 只看错误消息关键词，不知道 wiki_id。
          // exists=true 时用页面已有的 handovers[0] 补上 wiki_id / round_no。
          if (parsed.handover.exists && !parsed.handover.wiki_id) {
            parsed.handover.wiki_id = handovers[0]?.wiki_id;
            parsed.handover.round_no = handovers[0]?.round_no;
          }

          const decision = await handoffDialog(parsed);
          if (decision === 'open_wiki' && parsed.handover.wiki_id) {
            window.open(`/wiki/${parsed.handover.wiki_id}?project=${encodeURIComponent(projectKey)}`, '_blank', 'noopener');
          } else if (decision === 'create_and_open' || (decision === 'open_wiki' && !parsed.handover.wiki_id)) {
            // 只有两种情况会走到这里:
            //   a) 真的没有交接单 (exists=false → parse 已返回 create_and_open)
            //   b) exists=true 但页面也没 handovers 数据 (极少见,fallback)
            if (!task || handoverBusy) return;
            handoverBusy = true;
            try {
              const created = (await createHandover(task.task_key)).data;
              handovers = [created, ...handovers];
              window.open(`/wiki/${created.wiki_id}?project=${encodeURIComponent(projectKey)}`, '_blank', 'noopener');
            } catch (e) {
              toast.error(e instanceof ApiClientError ? e.message : '创建交接单失败');
            } finally {
              handoverBusy = false;
            }
          }
          // decision === 'later' → 用户自己取消了,啥也不做
        } else {
          toast.error(error.message);
        }
      } else {
        toast.error(error instanceof ApiClientError ? error.message : '状态修改失败');
      }
    } finally {
      submitting = false;
    }
  }

  // 子任务状态流转:权限镜像后端规则(管理员豁免;评审人任意;负责人仅限非完成列),按子任务自身角色判定。
  function subtaskStatusControl(item: TaskView) {
    const me = meStore.current;
    const exempt = isFlowExempt(me, members);
    const isReviewer = item.reviewer_id != null && item.reviewer_id === me?.id;
    const isAssignee = item.assignee_id != null && item.assignee_id === me?.id;
    const canChange = exempt || isReviewer || isAssignee;
    const canSetDone = exempt || isReviewer;
    const allowed = canSetDone ? statuses : statuses.filter((status) => status.category !== 'done');
    const current = statuses.find((status) => status.id === item.status_id) ?? null;
    const options =
      current && !allowed.some((status) => status.id === current.id) ? [...allowed, current] : allowed;
    return { canChange, options: canChange || !current ? options : [current] };
  }

  async function changeSubtaskStatus(item: TaskView, next: string) {
    if (!next || next === item.status_id) return;
    const targetCategory = statuses.find((status) => status.id === next)?.category;
    const resolution = await askResolution(item.task_type, targetCategory, item.resolution);
    if (resolution === null) return;
    try {
      const updated = (await transitionTask(item.task_key, next, resolution ? { resolution } : undefined, item.updated_at)).data;
      subtasks = subtasks.map((sub) => (sub.id === updated.id ? updated : sub));
      void refreshLogs();
    } catch (error) {
      if (isVersionConflict(error)) {
        toast.error('子任务已被他人修改，已为你刷新最新数据，请重试');
        subtasks = (await getSubtasks(taskKey)).data;
      } else {
        toast.error(error instanceof ApiClientError ? error.message : '状态修改失败');
      }
    }
  }

  // 子任务复选框快速切换完成/取消完成:有权限时点击在「完成状态」与「默认进行中状态」间切换。
  async function toggleSubtaskDone(item: TaskView) {
    const control = subtaskStatusControl(item);
    if (!control.canChange || !item.status_id) return;
    const doneStatus = statuses.find((status) => status.category === 'done');
    if (!doneStatus) return;
    const currentlyDone = subtaskDone(item);
    // 取消完成时回退到允许选项里的第一个非完成状态,保证符合权限规则。
    const fallback = control.options.find((status) => status.category !== 'done');
    const next = currentlyDone && fallback ? fallback.id : doneStatus.id;
    if (!next || next === item.status_id) return;
    const targetCategory = statuses.find((status) => status.id === next)?.category;
    const resolution = await askResolution(item.task_type, targetCategory, item.resolution);
    if (resolution === null) return;
    try {
      const updated = (await transitionTask(item.task_key, next, resolution ? { resolution } : undefined, item.updated_at)).data;
      subtasks = subtasks.map((sub) => (sub.id === updated.id ? updated : sub));
      void refreshLogs();
    } catch (error) {
      if (isVersionConflict(error)) {
        toast.error('子任务已被他人修改，已为你刷新最新数据，请重试');
        subtasks = (await getSubtasks(taskKey)).data;
      } else {
        toast.error(error instanceof ApiClientError ? error.message : '状态修改失败');
      }
    }
  }

  async function commitDate(field: 'start_at' | 'due_at', iso: string | null) {
    const patch = { [field]: iso ? new Date(iso).toISOString() : null } as TaskUpdateInput;
    await saveField(patch);
  }

  // 预估工时:失焦/回车提交,空值=清空;与后端同规则(0 < h ≤ 10000)先拦一道。
  async function commitEstimated(event: FocusEvent | KeyboardEvent) {
    if (!task) return;
    const input = event.currentTarget as HTMLInputElement;
    const raw = input.value.trim();
    const current = task.estimated_hours ?? '';
    if (raw === current || (raw === '' && current === '')) return;
    if (raw === '') {
      await saveField({ estimated_hours: null });
      return;
    }
    const hours = Number(raw);
    if (!Number.isFinite(hours) || hours <= 0 || hours > 10000) {
      toast.error('预估工时必须大于 0 且不超过 10000 小时');
      input.value = current;
      return;
    }
    await saveField({ estimated_hours: hours });
  }

  // 实际工时合计:来自后端 total_hours(分页下不随列表截断),与预估对照成「预估 vs 实际」。
  const workHoursTotal = $derived(Number(workLogTotalHours) || 0);

  async function refreshWorkLogs() {
    try {
      const res = (await listTaskWorkLogs(taskKey)).data;
      workLogs = res.items;
      workLogHasMore = res.has_more;
      workLogPage = 1;
      workLogTotalHours = res.total_hours ?? '0';
    } catch {
      // 工时刷新失败不打断主流程。
    }
  }

  // 加载更早的工时(倒序列表,新页追加到末尾),「加载更多」按钮在 has_more 时出现。
  async function loadMoreWorkLogs() {
    try {
      const res = (await listTaskWorkLogs(taskKey, { page: workLogPage + 1, page_size: 30 })).data;
      workLogs = [...workLogs, ...res.items];
      workLogHasMore = res.has_more;
      workLogPage += 1;
    } catch {
      // 翻页失败不打断。
    }
  }

  // 手动补录:主路径是完成时自动落账,这里只兜底漏记/补记。
  async function addWorkLog(event: SubmitEvent) {
    event.preventDefault();
    const hours = Number(wlHours);
    if (!wlDate) {
      toast.error('请选择日期');
      return;
    }
    if (!Number.isFinite(hours) || hours <= 0 || hours > 24) {
      toast.error('工时必须是 0-24 的正数');
      return;
    }
    wlBusy = true;
    try {
      await createWorkLog({ task_key: taskKey, work_date: wlDate, hours, description: wlNote.trim() || undefined });
      wlHours = '';
      wlNote = '';
      wlOpen = false;
      await refreshWorkLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '工时登记失败');
    } finally {
      wlBusy = false;
    }
  }

  async function saveCustomField(fieldKey: string, value: unknown) {
    if (!task || !canWriteCustomFields) return;
    customFieldBusy = true;
    try {
      // 只提交当前编辑的字段，不把其他字段的旧值一起带上去——
      // 否则故事点这类未填(空值)的字段会在下次编辑别的字段时被一起 POST，
      // 触发后端「必须是数字」的误报。
      const res = await upsertTaskCustomValues(task.task_key, { [fieldKey]: value });
      customValues = Object.fromEntries(res.data.map(v => [v.field_key, v.value]));
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '自定义字段保存失败');
    } finally {
      customFieldBusy = false;
    }
  }

  // 标题:始终可编辑,回车/失焦提交(与描述一致的所见即所得)。
  async function commitTitle() {
    if (!task) return;
    const next = titleDraft.trim();
    if (next === task.title) return;
    await saveField({ title: next });
  }

  function titleKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      event.preventDefault();
      void commitTitle();
    }
  }

  async function commitDesc() {
    if (!task) return;
    const next = descDraft.trim();
    if (next === (task.description ?? '')) return;
    await saveField({ description: next || null });
  }

  function resetSubtaskForm() {
    for (const item of subtaskFiles) if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
    subtaskTitle = '';
    subtaskDescription = '';
    subtaskAssigneeId = null;
    subtaskReviewerId = null;
    subtaskType = 'feature';
    subtaskStartAt = '';
    subtaskDueAt = '';
    subtaskFiles = [];
    subtaskRequestId = '';
    uploadTasks = uploadTasks.filter((item) => item.scope !== 'subtask');
  }

  function openSubtaskModal() {
    resetSubtaskForm();
    showSubtaskModal = true;
  }

  // 子任务负责人变化联动评审人：「负责人拆解、负责人验收」—— 拆给别人做（assignee 非自己）且
  // 没填评审人时，默认评审人 = 拆分者自己（可改）；自己拆给自己做则**不干预**，评审人由用户自己选
  // （自建自干也要评审，是否评审/评审给谁由负责人决定）。后端 `create_subtask` 有同一条默认逻辑兜底。
  function onSubtaskAssigneeChange(value: string | null) {
    subtaskAssigneeId = value;
    const me = meStore.current?.id ?? null;
    if (value && value !== me && !subtaskReviewerId) {
      subtaskReviewerId = me;
    }
  }

  function closeSubtaskModal() {
    if (submitting) return;
    showSubtaskModal = false;
    resetSubtaskForm();
  }

  // FileComposer 的 📎 选择/粘贴都走这里:暂存本地,子任务创建成功后并行上传。
  function addSubtaskFiles(files: File[]) {
    subtaskFiles = [
      ...subtaskFiles,
      ...files.map((file) => ({ id: crypto.randomUUID(), file, previewUrl: isImageFile(file) ? URL.createObjectURL(file) : null }))
    ];
  }

  function removeSubtaskFileById(id: string) {
    const item = subtaskFiles.find((candidate) => candidate.id === id);
    if (!item) return;
    if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
    subtaskFiles = subtaskFiles.filter((candidate) => candidate.id !== id);
  }

  async function addSubtask(event: SubmitEvent) {
    event.preventDefault();
    if (!subtaskTitle.trim()) {
      toast.error('子任务名称不能为空');
      return;
    }
    submitting = true;
    let created: TaskView | null = null;
    if (!subtaskRequestId) subtaskRequestId = crypto.randomUUID();
    try {
      // 继承当前状态,但完成列只有可定稿的人才能作为子任务初始状态,其余回落后端默认状态。
      const inherit = statuses.find((status) => status.id === task?.status_id);
      const statusId = inherit && (inherit.category !== 'done' || statusControl.canSetDone) ? inherit.id : undefined;
      created = (await createSubtask(taskKey, {
        title: subtaskTitle.trim(),
        description: subtaskDescription.trim() || undefined,
        task_type: subtaskType,
        status_id: statusId || undefined,
        assignee_id: subtaskAssigneeId,
        reviewer_id: subtaskReviewerId,
        start_at: subtaskStartAt ? new Date(subtaskStartAt).toISOString() : undefined,
        due_at: subtaskDueAt ? new Date(subtaskDueAt).toISOString() : undefined,
        client_request_id: subtaskRequestId
      })).data;

      const createdTaskKey = created.task_key;
      // 附件并行上传:全部结束后统一定夺。
      const trackedFiles = subtaskFiles.map(({ file }) => startUpload(file, 'subtask'));
      const results = await Promise.all(trackedFiles.map((tracked) => runUpload(tracked, createdTaskKey)));
      const uploaded = results.filter((item): item is Attachment => item !== null);
      if (uploaded.length !== trackedFiles.length) {
        const reason = trackedFiles
          .filter((tracked, index) => !results[index])
          .map((tracked) => tracked.error)
          .filter(Boolean)
          .join('；');
        throw new Error(reason || '部分附件上传失败');
      }

      subtasks = (await getSubtasks(taskKey)).data;
      showSubtaskModal = false;
      resetSubtaskForm();
    } catch (error) {
      const message = error instanceof ApiClientError ? error.message : '子任务创建失败';
      toast.error(
        created ? `子任务 ${created.task_key} 已创建，但附件保存失败：${message}。请在子任务详情页补充。` : message
      );
    } finally {
      submitting = false;
    }
  }

  async function addComment() {
    if (!commentBody.trim()) return;
    submitting = true;
    try {
      const created = (await createComment(taskKey, commentBody.trim(), pending.map((item) => item.id))).data;
      comments = [created, ...comments]; // 倒序(最新在前):新评论插到最前
      commentTotal += 1;
      commentBody = '';
      pending = [];
      attachments = (await listTaskAttachments(taskKey)).data;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '评论创建失败');
    } finally {
      submitting = false;
    }
  }

  // 加载更早的评论(倒序列表,新页追加到末尾),「加载更多」按钮在 has_more 时出现。
  async function loadMoreComments() {
    try {
      const res = (await listComments(taskKey, commentPage + 1, 30)).data;
      comments = [...comments, ...res.items];
      commentHasMore = res.has_more;
      commentPage += 1;
    } catch {
      // 翻页失败不打断。
    }
  }

  /** 把 `?comment=<id>` 指向的那条评论翻出来、滚过去、高亮。
   *  活动流默认只显示最近 5 条、评论还分页 —— 不先展开 / 翻页，DOM 里根本没有它。
   *  ⚠️ 不擅自切「活动」的 tab：只展开折叠，用户仍看得到评论旁边的变更记录。 */
  async function revealComment(id: string) {
    if (!id) return;
    feedExpanded = true;
    // 目标可能在更早的分页里；最多翻 10 页（300 条），够用也不会无限请求。
    let guard = 0;
    while (!comments.some((c) => c.id === id) && commentHasMore && guard++ < 10) {
      await loadMoreComments();
    }
    await tick();
    const el = document.getElementById(`comment-${id}`);
    if (!el) return;
    el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    highlightedComment = id;
  }

  async function removeComment(comment: Comment) {
    if (!(await confirmDialog({ title: '删除评论', message: '确定删除这条评论吗？', confirmLabel: '删除', danger: true }))) return;
    try {
      await deleteComment(comment.id);
      comments = comments.filter((item) => item.id !== comment.id);
      commentTotal = Math.max(0, commentTotal - 1);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '评论删除失败');
    }
  }

  async function removeTask() {
    if (!task || !(await confirmDialog({ title: '删除任务', message: `确定删除任务 ${task.task_key} 吗？删除后可在回收站恢复。`, confirmLabel: '删除', danger: true }))) return;
    try {
      await deleteTask(task.task_key, '用户从任务详情页发起删除');
      // 沉浸模式没有"外面"可回：跳走等于把 iframe 从裸壳导航出去（回不到聚焦态）。
      if (embed) toast.success(`已删除 ${task.task_key}`);
      else await goto(`/projects/${projectKey}/tasks`);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务删除失败');
    }
  }

  // 复制任务:后端复制字段与标签,评论/附件/依赖不随行,成功后直达新任务。
  async function duplicateTask() {
    if (!task || copying) return;
    copying = true;
    try {
      const created = (await copyTask(task.task_key)).data;
      if (embed) toast.success(`已复制为 ${created.task_key}`);
      else await goto(`/tasks/${created.task_key}`);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务复制失败');
      copying = false;
    }
  }

  // 评论正文安全渲染:先整体转义再高亮 @提及,mention 语法不引入注入面。
  const mentionPattern = /@([^\s@,，。.、;；:：!？?()（）[\]【】"'\n]{1,80})/g;
  function renderComment(body: string): string {
    const escaped = body
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
    return escaped.replace(mentionPattern, '<span class="mention">@$1</span>');
  }

  // 变更明细由后端 diff_display 收口（字段中文名 + ID 已 resolve 成名称），前端直接渲染。

  // 标签:popover 内输入回车新建,或点项目已有标签快速附上;× 移除关联。
  // 返回是否成功,供 LabelPicker 决定是否收起面板。
  async function addLabel(name: string): Promise<boolean> {
    if (!task || !name.trim() || labelBusy) return false;
    labelBusy = true;
    try {
      const label = (await addTaskLabel(task.task_key, name.trim())).data;
      if (!task.labels.some((item) => item.id === label.id)) task.labels = [...task.labels, label];
      if (!labels.some((item) => item.id === label.id)) labels = [...labels, label];
      return true;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '标签添加失败');
      return false;
    } finally {
      labelBusy = false;
    }
  }

  async function detachLabel(labelId: string) {
    if (!task) return;
    labelBusy = true;
    try {
      await removeTaskLabel(task.task_key, labelId);
      task.labels = task.labels.filter((item) => item.id !== labelId);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '标签移除失败');
    } finally {
      labelBusy = false;
    }
  }

  // 依赖边变化后重拉全项目边,让阶段链步骤条的拓扑分层立即反映新关系(失败静默,仅顺序回退)。
  function refreshProjectEdges() {
    void listProjectDependencies(projectKey)
      .then((res) => (projectEdges = res.data.items))
      .catch(() => {});
  }

  // 依赖:从下拉选中即建「阻塞我」关系;返回全量列表直接回填。
  async function pickDependency(taskKey: string) {
    if (!task) return;
    dependencyBusy = true;
    try {
      dependencies = (await addDependency(task.task_key, taskKey)).data;
      refreshProjectEdges();
      void refreshLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '依赖添加失败');
    } finally {
      dependencyBusy = false;
    }
  }

  async function detachDependency(dependencyId: string) {
    if (!task) return;
    const reason = await reasonDialog({
      title: '移除依赖',
      message: '请选择或填写移除该依赖的原因。',
      confirmLabel: '移除',
      danger: true,
      reasons: ['依赖已取消/删除', '改依赖其他任务', '需求变更，不再需要', '上下游关系调整']
    });
    if (reason == null) return;
    dependencyBusy = true;
    try {
      dependencies = (await removeDependency(task.task_key, dependencyId, reason)).data;
      refreshProjectEdges();
      void refreshLogs();
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '依赖移除失败');
    } finally {
      dependencyBusy = false;
    }
  }

  // 依赖候选:同项目、非自身、尚未建立「阻塞我」关系的任务。
  const dependencyOptions = $derived.by(() => {
    const linked = new Set((dependencies?.blocked_by ?? []).map((item) => item.task_id));
    return projectTasks.filter((item) => item.id !== task?.id && !linked.has(item.id));
  });
  const blockedByIncomplete = $derived(
    (dependencies?.blocked_by ?? []).filter((item) => !item.is_done)
  );
  // 父任务候选:可挂靠的根任务(当前任务自身除外)。
  const rootsForParent = $derived(rootTasks.filter((item) => item.id !== task?.id));
  // 状态候选:供自定义 Dropdown 使用(保留已完成回显项,避免空白)。
  const statusOptions = $derived(statusControl.options.map((status) => ({ value: status.id, label: status.name, category: status.category })));

  // 归属变更:根任务挂靠为子任务,或子任务脱离父任务转回主任务。
  async function changeParent(parentId: string | null) {
    if (!task) return;
    reparenting = true;
    try {
      const updated = (await updateTask(task.task_key, { parent_task_id: parentId, expected_updated_at: task.updated_at })).data;
      task = updated;
      // 归属变了,子任务列表与根任务选择集同步调整。
      subtasks = (await getSubtasks(taskKey)).data;
      rootTasks = parentId
        ? rootTasks.filter((item) => item.id !== updated.id)
        : [...rootTasks, updated];
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '任务归属修改失败');
    } finally {
      reparenting = false;
    }
  }

  // 描述正文是纯文本,贴进来的截图/文件自动转任务附件直接落库(进度行就显示在
  // 描述区附件列表里);剪贴板只有文本时放行,不影响正常文字粘贴。
  function onDescPaste(event: ClipboardEvent) {
    const files = Array.from(event.clipboardData?.items ?? [])
      .filter((item) => item.kind === 'file')
      .map((item) => item.getAsFile())
      .filter((file): file is File => !!file);
    if (!files.length) return;
    event.preventDefault();
    toast.info(files.length > 1 ? `${files.length} 个文件已转为任务附件上传` : `「${files[0].name}」已转为任务附件上传`);
    void uploadFiles(files, 'task');
  }

  // 选中文件后立刻上传:详情页文件直接落库,评论附件先进暂存区,提交时一并关联。
  // 分片上传带进度/取消,失败后可原地续传(服务端保留已传分片);多文件并行上传,
  // 每个文件独立会话互不阻塞,单个失败不影响其余文件。
  async function uploadFiles(files: File[], into: 'task' | 'pending') {
    if (!files.length) return;
    const oversize = files.filter((file) => file.size > MAX_ATTACHMENT_BYTES);
    if (oversize.length) toast.error(`${oversize.map((file) => file.name).join('、')} 超过 50MB 上限`);
    const accepted = files.filter((file) => file.size <= MAX_ATTACHMENT_BYTES);
    await Promise.all(accepted.map((file) => runUpload(startUpload(file, into), taskKey)));
  }

  // 上传一个已入队任务:成功即收起进度行,新附件同时出现在列表里;
  // 失败/取消保留进度行,供续传重试或手动移除(修复:完成后进度行常驻不消失)。
  async function runUpload(tracked: UploadTask, targetKey: string): Promise<Attachment | null> {
    try {
      const created = await uploadTaskAttachmentResumable(targetKey, tracked.file, {
        signal: tracked.controller.signal,
        onProgress: (progress) => {
          tracked.uploadedBytes = progress.uploadedBytes;
          tracked.speedBps = progress.speedBps;
          tracked.retries = progress.retries;
        }
      });
      if (tracked.scope === 'task') attachments = [...attachments, created];
      else if (tracked.scope === 'pending') pending = [...pending, created];
      uploadTasks = uploadTasks.filter((item) => item !== tracked);
      return created;
    } catch (error) {
      if (error instanceof DOMException && error.name === 'AbortError') {
        tracked.cancelled = true;
      } else {
        tracked.error = error instanceof ApiClientError ? error.message : '附件上传失败';
        if (tracked.scope !== 'subtask') toast.error(`${tracked.name}：${tracked.error}`);
      }
      tracked.done = true;
      return null;
    }
  }

  // 失败/取消后续传:服务端会话仍在,已传分片不重传。
  async function retryUpload(tracked: UploadTask) {
    tracked.error = null;
    tracked.cancelled = false;
    tracked.done = false;
    tracked.speedBps = 0;
    tracked.retries = 0;
    tracked.controller = new AbortController();
    await runUpload(tracked, taskKey);
  }

  function dismissUpload(tracked: UploadTask) {
    uploadTasks = uploadTasks.filter((item) => item !== tracked);
  }

  // FileComposer 按 id/key 移除待提交附件或上传任务。
  function dismissUploadById(key: string) {
    uploadTasks = uploadTasks.filter((item) => item.key !== key);
  }

  // 入队一个上传任务并返回其在响应式数组里的代理引用(回调里原地更新进度)。
  function startUpload(file: File, scope: UploadTask['scope']): UploadTask {
    const entry: UploadTask = {
      key: `${file.name}-${file.lastModified}-${Math.random().toString(36).slice(2, 8)}`,
      file,
      name: file.name,
      size: file.size,
      uploadedBytes: 0,
      speedBps: 0,
      retries: 0,
      error: null,
      done: false,
      cancelled: false,
      scope,
      controller: new AbortController()
    };
    uploadTasks = [...uploadTasks, entry];
    return uploadTasks[uploadTasks.length - 1];
  }

  function cancelUpload(item: UploadTask) {
    item.controller.abort();
  }

  // 大附件分段下载:按 Range 分段拉取并展示百分比,完成后触发浏览器保存。
  async function saveAttachment(item: Attachment) {
    if (downloads[item.id]) return;
    downloads[item.id] = { received: 0, total: item.byte_size };
    try {
      await downloadAttachmentSegmented(attachmentUrl(item.url), item.file_name, item.byte_size, {
        onProgress: (progress) => {
          downloads[item.id] = { received: progress.receivedBytes, total: progress.totalBytes };
        }
      });
    } catch (error) {
      toast.error(
        error instanceof Error && error.message ? `${item.file_name}：${error.message}` : `${item.file_name} 下载失败`
      );
    } finally {
      const { [item.id]: _removed, ...rest } = downloads;
      downloads = rest;
    }
  }

  async function removePending(item: Attachment) {
    pending = pending.filter((attachment) => attachment.id !== item.id);
    try {
      await deleteAttachment(item.id, '评论未提交，撤回暂存附件');
    } catch {
      toast.error('暂存附件已从评论移除，但服务端删除失败');
    }
  }

  async function removePendingById(id: string) {
    const item = pending.find((attachment) => attachment.id === id);
    if (item) await removePending(item);
  }

  // 删除附件不弹二次确认:附件列表就在描述区,误删可重新上传,确认弹窗反而打断操作。
  async function removeAttachment(item: Attachment) {
    try {
      await deleteAttachment(item.id, '用户从任务详情页删除附件');
      attachments = attachments.filter((attachment) => attachment.id !== item.id);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '附件删除失败');
    }
  }

  bindReload(() => void load());
</script>

{#if loading}
  <LoadingState label="正在加载任务详情…" />
{:else if !task}
  <div class="workspace-card state-box error-state">
    <strong>任务加载失败</strong>
    <a class="btn btn-primary" href="/projects">返回项目列表</a>
  </div>
{:else if task}
  <div class="task-page">
    {#snippet attachmentRow(item: Attachment, onRemove?: (item: Attachment) => void)}
      {@const kind = attachmentKind(item)}
      <div class="file-row">
        <span class="row-thumb">
          {#if isImageAttachment(item)}
            <img src={attachmentUrl(item.url)} alt={item.file_name} loading="lazy" />
          {:else}
            <span class="ext-badge kind-{kind}">{fileExt(item.file_name)}</span>
          {/if}
        </span>
        <span class="row-main">
          <span class="row-line">
            <span class="file-title" title={item.file_name}>
              {#if canPreviewAttachment(item)}
                <button class="file-name kind-{kind}" type="button" title="预览" onclick={() => (previewItem = item)}>{item.file_name}</button>
              {:else if isSegmentedDownload(item)}
                <button class="file-name kind-{kind}" type="button" disabled={Boolean(downloads[item.id])} onclick={() => saveAttachment(item)}>{item.file_name}</button>
              {:else}
                <a class="file-name kind-{kind}" href={attachmentUrl(item.url)} target="_blank" rel="noreferrer">{item.file_name}</a>
              {/if}
            </span>
            <small>{formatBytes(item.byte_size)}</small>
            {#if downloads[item.id]}<small class="state">下载中 {downloadPercent(item)}%</small>{/if}
          </span>
          {#if downloads[item.id]}<span class="row-bar"><i style:width={`${downloadPercent(item)}%`}></i></span>{/if}
        </span>
        {#if onRemove}
          <span class="row-actions">
            <button class="btn btn-sm btn-danger icon-btn" type="button" title={`删除 ${item.file_name}`} aria-label={`删除 ${item.file_name}`} onclick={() => onRemove?.(item)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
            </button>
          </span>
        {/if}
      </div>
    {/snippet}

    {#snippet uploadRow(item: UploadTask)}
      {@const percent = item.size > 0 ? Math.min(100, Math.floor((item.uploadedBytes / item.size) * 100)) : 0}
      {@const failed = Boolean(item.error) || item.cancelled}
      <div class="file-row" class:failed>
        <span class="row-thumb"><span class="ext-badge" class:danger={failed}>{fileExt(item.name)}</span></span>
        <span class="row-main">
          <span class="row-line">
            <span class="file-title" title={item.name}>{item.name}</span>
            {#if failed}
              <small class="row-error">{item.cancelled ? '已取消' : item.error}</small>
            {:else}
              <small>{formatBytes(item.uploadedBytes)} / {formatBytes(item.size)}</small>
              {#if item.speedBps > 0}<small>{formatBytes(item.speedBps)}/s</small>{/if}
              {#if item.retries > 0}<small>重试中</small>{/if}
              <small class="state">{percent}%</small>
            {/if}
          </span>
          {#if !failed}<span class="row-bar"><i style:width={`${percent}%`}></i></span>{/if}
        </span>
        <span class="row-actions live">
          {#if failed}
            <button class="row-chip" type="button" onclick={() => void retryUpload(item)}>续传重试</button>
            <button class="row-chip danger" type="button" onclick={() => dismissUpload(item)}>移除</button>
          {:else}
            <button class="btn-sm btn-muted" type="button" title="取消上传" onclick={() => cancelUpload(item)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
            </button>
          {/if}
        </span>
      </div>
    {/snippet}

    {#if !embed}
      <nav class="breadcrumb" aria-label="任务路径">
        <a href="/tasks">任务</a>
        <span>/</span>
        <a href={`/projects/${projectKey}/tasks`}>{projectKey}</a>
        {#if parentTask}
          <span>/</span>
          <a href={`/tasks/${parentTask.task_key}`}>{parentTask.task_key}</a>
        {/if}
        <span>/</span>
        <span>{task.task_key}</span>
      </nav>
    {/if}

    {#if chainLabel}
      <ChainSteps {projectKey} currentTaskKey={task.task_key} {chainLabel} tasks={projectTasks} edges={projectEdges} {statuses} />
    {/if}

    <header class="task-header">
      <div class="title-row">
        <input
          class="task-title-input"
          bind:value={titleDraft}
          maxlength="200"
          aria-label="任务标题"
          placeholder="任务标题"
          onkeydown={titleKeydown}
          onblur={() => void commitTitle()}
        />
      </div>
      <div class="header-actions">
        <ActionMenu
          actions={[
            { value: 'duplicate', label: '复制' },
            ...(canDeleteCurrentTask ? [{ value: 'delete', label: '删除', danger: true }] : [])
          ]}
          ariaLabel="更多操作"
          panelWidth={130}
          onselect={(action) => {
            if (action === 'duplicate') void duplicateTask();
            else if (action === 'delete') void removeTask();
          }}
        />
      </div>
      <div class="meta-row">
        <StatusBadge name={currentStatus?.name ?? statusName(task.status_id)} category={currentStatus?.category ?? 'todo'} static />
        <span class="meta-item">
          <Avatar name={task.assignee_name ?? '?'} size={20} />
          <span class="name">{task.assignee_name ?? '未分配'}</span> 负责
        </span>
        <span class="meta-item">
          <Avatar name={task.reviewer_name ?? '?'} size={20} />
          <span class="name">{task.reviewer_name ?? '未设置'}</span> 评审
        </span>
        {#if task.due_at}
          <span class="meta-item" class:overdue={isOverdue}>截止 {new Date(task.due_at).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' })}</span>
        {/if}
        <span class="meta-item mono">#{task.task_number}</span>
        <span class="meta-item">更新于 {fmtTime(task.updated_at)}</span>
      </div>
    </header>

    <div class="layout">
      <main>
        <section class="block">
          <div class="block-head">
            <h2>描述</h2>
            <span class="spacer"></span>
            <input type="file" multiple hidden bind:this={taskFileInput} onchange={(event) => uploadFiles(Array.from((event.currentTarget as HTMLInputElement).files ?? []), 'task')} />
            <button class="ghost-add" type="button" disabled={uploading} onclick={() => taskFileInput?.click()} title="上传附件">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
              <span>上传附件</span>
            </button>
          </div>
          <div class="desc-field" class:focused={descFocused}>
            <textarea
              class="desc-editor"
              bind:value={descDraft}
              bind:this={descEl}
              aria-label="任务描述"
              placeholder="点击添加描述…"
              onpaste={onDescPaste}
              onfocus={() => (descFocused = true)}
              onblur={() => {
                descFocused = false;
                void commitDesc();
              }}
              onkeydown={(event) => {
                if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
                  event.preventDefault();
                  void commitDesc();
                  descEl?.blur();
                }
              }}
            ></textarea>

            <div class="desc-attachments">
              <AttachmentField
                label="上传附件"
                placeholder="＋ 添加文件"
                attachments={taskAttachments}
                uploads={uploadTasks.filter((item) => item.scope === 'task')}
                busy={uploading}
                hideAdd
                onFiles={(files) => void uploadFiles(files, 'task')}
                onRemove={(item) => void removeAttachment(item)}
              >
                {#snippet itemRow({ item, onRemove })}
                  {@render attachmentRow(item, onRemove)}
                {/snippet}
                {#snippet uploadItemRow({ item })}
                  {@render uploadRow(item as UploadTask)}
                {/snippet}
              </AttachmentField>
            </div>
          </div>
        </section>

        <section class="block">
          <div class="block-head">
            <h2>关联文档</h2>
            {#if wikiLinks.length}<span class="count">{wikiLinks.length}</span>{/if}
            <span class="spacer"></span>
            {#if canLinkWiki}
              <button class="ghost-add" type="button" onclick={() => void openWikiPicker()} disabled={wikiBusy}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
                <span>关联文档</span>
              </button>
            {/if}
          </div>
          {#if wikiLinks.length}
            <div class="wiki-link-list">
              {#each wikiLinks as link (link.link_id)}
                <div class="wiki-link-row">
                  <span class="glyph" aria-hidden="true">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/></svg>
                  </span>
                  <a class="title" href={`/wiki/${link.wiki_id}?project=${encodeURIComponent(projectKey)}`} title={link.title} onclick={(event) => docTitleClick(event, link.wiki_id, link.title)}>{link.title}</a>
                  <span class="meta">v{link.version} · 更新于 {fmtTime(link.last_modified_at)}{#if link.source === 'inherited'} · 继承自 {link.source_task_key}{/if}</span>
                  {#if link.source !== 'inherited' && canLinkWiki}
                    <button class="btn btn-sm btn-danger icon-btn" type="button" title="解挂文档" aria-label={`解挂 ${link.title}`} disabled={wikiBusy} onclick={() => void unlinkWiki(link)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
                    </button>
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <EmptyState title="暂无关联文档" size="sm" />
          {/if}
        </section>

        {#if docMentionsOnly.length}
          <section class="block">
            <div class="block-head">
              <h2>正文提到</h2>
              <span class="count">{docMentionsOnly.length}</span>
            </div>
            <!-- 与「关联文档」区分开：这些文档只是**正文里写了任务编号**，不是显式关联，
                 所以不给解挂按钮、也不并进上面那个列表。
                 ⚠️ 已经在上面「关联文档」里列过的**不在这里重复**（见 `docMentionsOnly`）。 -->
            <p class="mention-hint">这些文档的正文里写了任务编号 {task?.task_key}，不是显式关联。</p>
            <div class="wiki-link-list">
              {#each docMentionsOnly as m (m.wiki_id)}
                <div class="wiki-link-row">
                  <span class="glyph" aria-hidden="true">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/></svg>
                  </span>
                  <a class="title" href={`/wiki/${m.wiki_id}?project=${encodeURIComponent(projectKey)}`} title={m.title} onclick={(event) => docTitleClick(event, m.wiki_id, m.title)}>{m.title}</a>
                  <span class="meta">v{m.version} · 更新于 {fmtTime(m.last_modified_at)}</span>
                </div>
              {/each}
            </div>
          </section>
        {/if}

        {#if !task.parent_task_id}
          <section class="block">
            <div class="block-head">
              <h2>子任务</h2>
              {#if subtasks.length}<span class="count">{doneSubtasks} / {subtasks.length}</span>{/if}
              <span class="spacer"></span>
              <button class="ghost-add" type="button" onclick={openSubtaskModal} disabled={submitting}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
                <span>新建子任务</span>
              </button>
            </div>
            {#if subtasks.length}
              <div class="subtask-list">
                {#each subtasks as subtask (subtask.id)}
                  {@const control = subtaskStatusControl(subtask)}
                  <div class="subtask" class:done={subtaskDone(subtask)}>
                    <button
                      class="checkbox"
                      class:checked={subtaskDone(subtask)}
                      class:clickable={control.canChange}
                      type="button"
                      aria-label={subtaskDone(subtask) ? `撤消 ${subtask.title} 完成` : `标记 ${subtask.title} 完成`}
                      disabled={!control.canChange}
                      onclick={() => void toggleSubtaskDone(subtask)}
                    >{#if subtaskDone(subtask)}<Icon name="check" size={10} />{/if}</button>
                    <a class="title" href={`/tasks/${subtask.task_key}`} title={subtask.title}>{subtask.title}</a>
                    {#if control.canChange}
                      <Dropdown
                        value={subtask.status_id}
                        options={control.options.map((s) => ({ value: s.id, label: s.name, category: s.category }))}
                        ariaLabel={`${subtask.title} 状态`}
                        class="subtask-status-dropdown"
                        onselect={(id) => void changeSubtaskStatus(subtask, id)}
                      >
                        {#snippet trigger({ option })}
                          <span class="status-pill cat-{option?.category ?? 'todo'}">
                            <i class="dot"></i>{option?.label ?? statusName(subtask.status_id)}
                          </span>
                        {/snippet}
                        {#snippet option({ option })}
                          <span class="status-pill cat-{option.category ?? 'todo'}">
                            <i class="dot"></i>{option.label}
                          </span>
                        {/snippet}
                      </Dropdown>
                    {:else}
                      <span class="status-name">{statusName(subtask.status_id)}</span>
                    {/if}
                    {#if subtask.resolution}
                      <span class="resolution-badge" title="关闭结论"><i class="dot" style={`background:${resolutionColor(subtask.resolution)}`}></i>{resolutionLabel(subtask.resolution)}</span>
                    {/if}
                  </div>
                {/each}
              </div>
            {:else}
              <EmptyState title="暂无子任务" size="sm" />
            {/if}
          </section>
        {/if}

        {#if !task.parent_task_id}
          <section class="block">
            <div class="block-head">
              <h2>交接单</h2>
              {#if handovers.length}<span class="count">{handovers.length}</span>{/if}
              <span class="spacer"></span>
              {#if canWriteHandover}
                <button class="ghost-add" type="button" onclick={() => void createRound()} disabled={handoverBusy}>
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
                  <span>新建本轮交接单</span>
                </button>
              {/if}
            </div>
            {#if bugSubtasks.length}
              <p class="gate-quality" title="本任务下挂的缺陷子任务；放行前请确认未关闭缺陷已有安排">
                <span>缺陷 {bugSubtasks.length}</span>
                <span class="sep" aria-hidden="true">·</span>
                <span class:warn={openBugCount > 0}>未关闭 {openBugCount}</span>
                {#each bugResolutionDist as dist (dist.label)}
                  <span class="sep" aria-hidden="true">·</span>
                  <span>{dist.label} {dist.count}</span>
                {/each}
              </p>
            {/if}
            {#if handovers.length}
              <div class="handover-list">
                {#each handovers as item (item.id)}
                  {@const badge = handoverBadge(item)}
                  <div class="handover-row">
                    <span class="round">第 {item.round_no} 轮</span>
                    {#if item.wiki_title}
                      <a class="title" href={`/wiki/${item.wiki_id}?project=${encodeURIComponent(projectKey)}`} title={item.wiki_title} onclick={(event) => docTitleClick(event, item.wiki_id, item.wiki_title)}>{item.wiki_title}</a>
                    {:else}
                      <span class="title muted">（单据文档已删除）</span>
                    {/if}
                    <span class="ho-badge {badge.tone}">{badge.text}</span>
                    {#if item.outcome}
                      <span class="meta">{fmtTime(item.reviewed_at ?? item.created_at)}</span>
                    {/if}
                    {#if canWriteHandover && item.round_no === handovers[0].round_no}
                      <button class="btn btn-sm btn-danger icon-btn" type="button" title="删除本轮交接单" aria-label={`删除第 ${item.round_no} 轮交接单`} disabled={handoverBusy} onclick={() => void removeHandover(item)}>
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
                      </button>
                    {/if}
                  </div>
                {/each}
              </div>
              <p class="handover-hint">交付方写「交付内容」，评审方写「评审结果」；轮一张，旧单留档。</p>
            {:else}
              <EmptyState title="暂无交接单" size="sm" />
            {/if}
          </section>
        {/if}

        <section class="block">
          <div class="block-head"><h2>活动</h2></div>
          <div class="tabs" role="tablist" aria-label="活动过滤">
            <button class="tab" class:active={activityTab === 'all'} role="tab" aria-selected={activityTab === 'all'} type="button" onclick={() => (activityTab = 'all')}>全部</button>
            <button class="tab" class:active={activityTab === 'comments'} role="tab" aria-selected={activityTab === 'comments'} type="button" onclick={() => (activityTab = 'comments')}>评论<span class="n">{commentTotal}</span></button>
            <button class="tab" class:active={activityTab === 'changes'} role="tab" aria-selected={activityTab === 'changes'} type="button" onclick={() => (activityTab = 'changes')}>变更记录<span class="n">{changeLogs.length}</span></button>
          </div>

          <div class="composer">
            <FileComposer
              value={commentBody}
              onchange={(v) => (commentBody = v)}
              placeholder="添加评论…支持 @提及项目成员"
              ariaLabel="评论内容"
              submitLabel="评论"
              canSubmit={commentBody.trim().length > 0}
              busy={submitting || uploading}
              files={pending.map((item) => ({ id: item.id, name: item.file_name, size: item.byte_size, url: item.url, mime: item.mime_type }))}
              uploads={uploadTasks.filter((item) => item.scope === 'pending').map((item) => ({ key: item.key, name: item.name, size: item.size, uploadedBytes: item.uploadedBytes, error: item.error, cancelled: item.cancelled }))}
              onFiles={(files) => void uploadFiles(files, 'pending')}
              onRemoveFile={(id) => void removePendingById(id)}
              onRemoveUpload={(key) => dismissUploadById(key)}
              onSubmit={() => void addComment()}
            />
          </div>

          <div class="feed">
            {#each collapsedFeed as item (item.kind === 'comment' ? item.comment.id : item.log.id)}
              {#if item.kind === 'comment'}
                <article class="event" id={`comment-${item.comment.id}`} class:focused={highlightedComment === item.comment.id}>
                  <div class="rail">
                    <span class="glyph comment-glyph"><Avatar name={item.comment.author_name} size={22} /></span>
                  </div>
                  <div class="body">
                    <div class="head">
                      <strong>{item.comment.author_name}</strong>
                      <span class="tag">评论</span>
                      <span class="head-meta">
                        <button class="btn btn-sm btn-danger icon-btn" type="button" title="删除评论" aria-label="删除评论" onclick={() => void removeComment(item.comment)}>
                          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/></svg>
                        </button>
                        <time>{fmtTime(item.comment.created_at)}</time>
                      </span>
                    </div>
                    <p class="content">{@html renderComment(item.comment.body)}</p>
                    {#if item.comment.attachments?.length}
                      <div class="file-list comment-files">
                        {#each item.comment.attachments as attachment (attachment.id)}
                          {@render attachmentRow(attachment)}
                        {/each}
                      </div>
                    {/if}
                  </div>
                </article>
              {:else}
                <article class="event">
                  <div class="rail">
                    {#if item.log.module === 'wiki'}
                      <span class="glyph change-glyph" aria-hidden="true">
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/></svg>
                      </span>
                    {:else}
                      <span class="glyph change-glyph" aria-hidden="true">↻</span>
                    {/if}
                  </div>
                  <div class="body">
                    <div class="head">
                      <strong>{actorName(item.log)}</strong>
                      {#if item.log.module === 'wiki' && item.log.action !== 'delete' && item.log.target_id}
                        <a class="event-text event-link" href={`/wiki/${item.log.target_id ?? ''}?project=${encodeURIComponent(projectKey)}`} title={item.log.summary}>{item.log.summary}</a>
                      {:else}
                        <span class="event-text" title={item.log.summary}>{item.log.summary}</span>
                      {/if}
                      <span class="tag tag-change">{item.log.module === 'wiki' ? '文档' : '变更'}</span>
                      <span class="head-meta"><time>{fmtTime(item.log.created_at)}</time></span>
                    </div>
                    {#if item.log.module !== 'wiki' && item.log.diff_display?.length}
                      <div class="detail">
                        {#each item.log.diff_display as d}
                          <span><b>{d.label}</b>{d.value}</span>
                        {/each}
                      </div>
                    {/if}
                  </div>
                </article>
              {/if}
            {:else}
              <EmptyState title="还没有相关活动" size="sm" />
            {/each}
            {#if commentHasMore}
              <button class="feed-expand" type="button" onclick={() => void loadMoreComments()}>加载更多评论</button>
            {/if}
          </div>
          {#if feedCollapsed}
            <button class="feed-expand" type="button" onclick={() => (feedExpanded = !feedExpanded)}>
              {feedExpanded ? '收起' : `展开更多（${visibleFeed.length - FEED_COLLAPSE_THRESHOLD}）`}
            </button>
          {/if}
        </section>
      </main>

      <aside>
        <div class="panel">
          <div class="panel-title">属性</div>
          <div class="props">
            <div class="prop">
              <span class="prop-label">状态</span>
              <span class="prop-value">
                <Dropdown
                  value={task.status_id}
                  options={statusOptions}
                  ariaLabel="任务状态"
                  class="prop-status-dropdown"
                  align="right"
                  disabled={!statusControl.canChange || submitting}
                  onselect={(id) => void changeStatusId(id)}
                >
                  {#snippet trigger({ option })}
                    <span class="status-pill cat-{option?.category ?? 'todo'}">
                      <i class="dot"></i>{option?.label ?? statusName(task!.status_id)}
                    </span>
                  {/snippet}
                  {#snippet option({ option })}
                    <span class="status-pill cat-{option.category ?? 'todo'}">
                      <i class="dot"></i>{option.label}
                    </span>
                  {/snippet}
                </Dropdown>
              </span>
            </div>
            {#if task.task_type === 'bug' && currentStatus?.category === 'done'}
              <div class="prop">
                <span class="prop-label">关闭结论</span>
                <span class="prop-value">
                  <Dropdown
                    value={task.resolution ?? 'fixed'}
                    options={RESOLUTION_OPTIONS}
                    ariaLabel="关闭结论"
                    align="right"
                    disabled={propBusy}
                    onselect={(value) => void saveField({ resolution: value })}
                  >
                    {#snippet trigger({ option })}
                      <span class="resolution-choice">
                        <i class="dot" style={`background:${resolutionColor(option?.value ?? null)}`}></i>{option?.label ?? ''}
                      </span>
                    {/snippet}
                    {#snippet option({ option })}
                      <span class="resolution-choice">
                        <i class="dot" style={`background:${resolutionColor(option.value)}`}></i>{option.label}
                      </span>
                    {/snippet}
                  </Dropdown>
                </span>
              </div>
            {/if}
            <div class="prop">
              <span class="prop-label">负责人</span>
              <span class="prop-value">
                <MemberPicker
                  value={task.assignee_id}
                  {members}
                  disabled={propBusy}
                  onchange={(value) => saveField({ assignee_id: value })}
                  ariaLabel="设置负责人"
                  align="right"
                />
              </span>
            </div>
            <div class="prop">
              <span class="prop-label">评审人</span>
              <span class="prop-value">
                <MemberPicker
                  value={task.reviewer_id}
                  {members}
                  disabled={propBusy}
                  onchange={(value) => saveField({ reviewer_id: value })}
                  ariaLabel="设置评审人"
                  align="right"
                />
              </span>
            </div>
            <label class="prop">
              <span class="prop-label">类型</span>
              <span class="prop-value">
                <Dropdown
                  value={task.task_type}
                  options={taskTypeOptions.map((option) => ({ value: option.value, label: option.label }))}
                  ariaLabel="任务类型"
                  class="prop-status-dropdown"
                  align="right"
                  disabled={propBusy}
                  onselect={(value) => void saveField({ task_type: value })}
                >
                  {#snippet trigger({ option })}
                    {#if option}<TaskTypePill taskType={option.value} />{:else}未设置{/if}
                  {/snippet}
                  {#snippet option({ option })}
                    <TaskTypePill taskType={option.value} />
                  {/snippet}
                </Dropdown>
              </span>
            </label>
            <label class="prop">
              <span class="prop-label">优先级</span>
              <span class="prop-value">
                <Dropdown
                  value={task.priority}
                  options={priorityOptions.map((option) => ({ value: option.value, label: option.label }))}
                  ariaLabel="优先级"
                  class="prop-status-dropdown"
                  align="right"
                  disabled={propBusy}
                  onselect={(value) => void saveField({ priority: value as Priority })}
                >
                  {#snippet trigger({ option })}
                    {#if option}<PriorityPill priority={option.value} />{:else}未设置{/if}
                  {/snippet}
                  {#snippet option({ option })}
                    <PriorityPill priority={option.value} />
                  {/snippet}
                </Dropdown>
              </span>
            </label>
            <label class="prop">
              <span class="prop-label">里程碑</span>
              <span class="prop-value">
                <Dropdown
                  value={task.milestone_id ?? ''}
                  options={[{ value: '', label: '未关联' }, ...milestones.map((m) => ({ value: m.id, label: `${m.name}${m.due_date ? ` · ${m.due_date}` : ''}` }))]}
                  ariaLabel="关联里程碑"
                  class="prop-status-dropdown"
                  align="right"
                  disabled={propBusy}
                  onselect={(value) => void saveField({ milestone_id: value || null })}
                />
              </span>
            </label>
            <div class="prop prop-periods">
              <span class="prop-label">周期</span>
              <span class="prop-value">
                {#if task.periods.length}
                  <span class="period-chips">
                    {#each task.periods as p (p.id)}
                      <span class={`period-chip ${p.status}`} class:deferred={!!p.deferred_at} title={p.deferred_at ? '已顺延出该周期' : periodStatusText(p.status)}>{p.name}</span>
                    {/each}
                  </span>
                {:else}
                  <span class="prop-muted">未关联</span>
                {/if}
                {#if !task.parent_task_id}
                  <button class="prop-edit-btn" type="button" onclick={openPeriodEdit} disabled={propBusy} aria-label="编辑周期">
                    编辑
                  </button>
                {/if}
              </span>
            </div>
            <div class="prop prop-labels">
              <span class="prop-label">标签</span>
              <span class="prop-value">
                <LabelPicker
                  labels={labels}
                  attached={task.labels}
                  busy={labelBusy}
                  onadd={addLabel}
                  onremove={(id) => void detachLabel(id)}
                  ariaLabel="标签选择"
                  align="right"
                />
              </span>
            </div>
            <label class="prop">
              <span class="prop-label">开始</span>
              <span class="prop-value">
                <DatePicker
                  value={task.start_at ? isoToLocalInput(task.start_at) : null}
                  ariaLabel="开始时间"
                  class="prop-date-picker"
                  align="right"
                  disabled={propBusy}
                  onchange={(iso) => void commitDate('start_at', iso)}
                />
              </span>
            </label>
            <label class="prop">
              <span class="prop-label">截止</span>
              <span class="prop-value">
                <DatePicker
                  value={task.due_at ? isoToLocalInput(task.due_at) : null}
                  ariaLabel="截止时间"
                  class="prop-date-picker"
                  align="right"
                  disabled={propBusy}
                  onchange={(iso) => void commitDate('due_at', iso)}
                />
              </span>
            </label>
            <label class="prop">
              <span class="prop-label" title="预估工时(小时)">预估</span>
              <span class="prop-value">
                <input
                  class="field small prop-hours"
                  type="number"
                  min="0"
                  max="10000"
                  step="0.5"
                  value={task.estimated_hours ?? ''}
                  placeholder="—"
                  aria-label="预估工时(小时)"
                  disabled={propBusy}
                  onblur={(event) => void commitEstimated(event)}
                  onkeydown={(event) => { if (event.key === 'Enter') (event.currentTarget as HTMLInputElement).blur(); }}
                />
              </span>
            </label>
          </div>
        </div>

        <div class="panel">
          <div class="panel-title">
            工时
            <span class="wl-total" title={task.estimated_hours ? `预估 ${task.estimated_hours}h` : '未设置预估工时'}>
              实际 {workHoursTotal.toFixed(1)}h{#if task.estimated_hours} / 预估 {task.estimated_hours}h{/if}
            </span>
          </div>
          <div class="wl-list">
            {#each workLogs as log (log.id)}
              <div class="wl-row">
                <time class="wl-date">{log.work_date.slice(5)}</time>
                <strong class="wl-hours">{Number(log.hours)}h</strong>
                <span class="wl-user">{log.user_name}</span>
                {#if log.description}<span class="wl-note" title={log.description}>{log.description}</span>{/if}
              </div>
            {:else}
              <EmptyState title="暂无工时,完成任务自动登记" size="sm" />
            {/each}
          </div>
          {#if workLogHasMore}
            <button class="feed-expand" type="button" onclick={() => void loadMoreWorkLogs()}>加载更多工时</button>
          {/if}
          <button class="ghost-add wl-add" type="button" onclick={() => (wlOpen = true)}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg><span>补录工时</span></button>
        </div>

        {#if customFieldDefs.length > 0}
          <div class="panel custom-field-panel">
            <div class="panel-title">自定义字段</div>
            <div class="props">
              {#each customFieldDefs as def (def.id)}
                {@const val = customValues[def.field_key] ?? null}
                <div class="prop">
                  <span class="prop-label" title={def.field_name}>{def.field_name}{#if def.is_required}<em class="cf-required">*</em>{/if}</span>
                  <span class="prop-value">
                    {#if def.field_type === 'text'}
                      <input
                        class="field small cf-text"
                        type="text"
                        value={val === null ? '' : String(val)}
                        placeholder={`${def.field_name}`}
                        disabled={customFieldBusy || !canWriteCustomFields}
                        onblur={(e) => saveCustomField(def.field_key, (e.target as HTMLInputElement).value || null)}
                        onkeydown={(e) => { if (e.key === 'Enter') (e.target as HTMLInputElement).blur(); }}
                      />
                    {:else if def.field_type === 'number'}
                      <input
                        class="field small cf-number"
                        type="number"
                        value={val === null ? '' : String(val)}
                        disabled={customFieldBusy || !canWriteCustomFields}
                        onblur={(e) => {
                          const raw = (e.target as HTMLInputElement).value;
                          saveCustomField(def.field_key, raw === '' ? null : Number(raw));
                        }}
                      />
                    {:else if def.field_type === 'single_select'}
                      <Dropdown
                        value={val === null ? '' : String(val)}
                        options={[{ value: '', label: '—' }, ...(Array.isArray(def.options) ? def.options.map((o) => ({ value: String(o), label: String(o) })) : [])]}
                        ariaLabel={`${def.field_name}`}
                        class="cf-field-dropdown"
                        align="right"
                        disabled={customFieldBusy || !canWriteCustomFields}
                        onselect={(value) => void saveCustomField(def.field_key, value || null)}
                      />
                    {:else if def.field_type === 'multi_select'}
                      {#if Array.isArray(def.options)}
                        <div class="cf-multi">
                          {#each def.options as opt (opt)}
                            <label class="cf-check">
                              <input
                                type="checkbox"
                                disabled={customFieldBusy || !canWriteCustomFields}
                                checked={Array.isArray(val) && val.includes(opt)}
                                onchange={(e) => {
                                  const checked = (e.target as HTMLInputElement).checked;
                                  const current = Array.isArray(val) ? [...val] : [];
                                  const next = checked ? [...current, opt] : current.filter(v => v !== opt);
                                  saveCustomField(def.field_key, next);
                                }}
                              />
                              <span>{opt}</span>
                            </label>
                          {/each}
                        </div>
                      {/if}
                    {/if}
                  </span>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        <div class="panel">
          <div class="panel-title">
            依赖
            {#if blockedByIncomplete.length}
              <span class="dep-count" title={`${blockedByIncomplete.length} 个未完成依赖阻塞当前任务`}>{blockedByIncomplete.length} 阻塞</span>
            {/if}
          </div>
          {#if dependencies}
            <div class="dep-list">
              <div class="dep-group">
                <span class="dep-dir">阻塞我</span>
                <div class="dep-add-inline">
                  <DependencyPicker
                    tasks={dependencyOptions}
                    busy={dependencyBusy}
                    ariaLabel="选择依赖任务"
                    onpick={(taskKey) => void pickDependency(taskKey)}
                  />
                </div>
                {#each dependencies.blocked_by as item (item.dependency_id)}
                  <div class="dep-row">
                    <a href={`/tasks/${item.task_key}`} class:done={item.is_done} title={item.title}>
                      <code>{item.task_key}</code>
                      <span class="dep-title">{item.title}</span>
                      <span class="dep-status cat-{item.status_category || 'todo'}">{item.status_name}</span>
                    </a>
                    <button class="btn btn-sm btn-danger icon-btn" type="button" title={`移除 ${item.title}`} aria-label={`移除 ${item.title}`} disabled={dependencyBusy} onclick={() => detachDependency(item.dependency_id)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
                    </button>
                  </div>
                {/each}
              </div>
              <div class="dep-group">
                <span class="dep-dir">我阻塞</span>
                {#each dependencies.blocks as item (item.dependency_id)}
                  <div class="dep-row">
                    <a href={`/tasks/${item.task_key}`} class:done={item.is_done} title={item.title}>
                      <code>{item.task_key}</code>
                      <span class="dep-title">{item.title}</span>
                      <span class="dep-status cat-{item.status_category || 'todo'}">{item.status_name}</span>
                    </a>
                    <button class="btn btn-sm btn-danger icon-btn" type="button" title={`移除 ${item.title}`} aria-label={`移除 ${item.title}`} disabled={dependencyBusy} onclick={() => detachDependency(item.dependency_id)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
                    </button>
                  </div>
                {:else}
                  <EmptyState title="无" size="sm" />
                {/each}
              </div>
            </div>
          {/if}
        </div>

        <div class="panel">
          <div class="panel-title">任务归属</div>
          {#if parentTask}
            <div class="dep-list">
              <div class="dep-group">
                <span class="dep-dir">父任务</span>
                <a class="dep-row parent-link" href={`/tasks/${parentTask.task_key}`}>
                  <code>{parentTask.task_key}</code>
                  <span class="dep-title">{parentTask.title}</span>
                </a>
              </div>
            </div>
            <button class="btn btn-secondary panel-ghost" type="button" onclick={() => changeParent(null)} disabled={reparenting}>
              {reparenting ? '处理中…' : '脱离父任务'}
            </button>
          {:else}
            <div class="dep-add">
              <ParentTaskPicker
                tasks={rootsForParent}
                busy={reparenting}
                ariaLabel="选择父任务"
                onpick={(parentId) => void changeParent(parentId)}
              />
            </div>
          {/if}
        </div>
      </aside>
    </div>
  </div>
{/if}

<Modal open={wlOpen} title="补录工时" width={420} onClose={() => (wlOpen = false)}>
  <form id="work-log-form" class="form-stack" onsubmit={addWorkLog}>
    <div class="wl-modal-row">
      <label>
        <span>日期 <em>*</em></span>
        <DatePicker value={wlDate || null} withTime={false} ariaLabel="工时日期" class="boxed" disabled={wlBusy} onchange={(iso) => (wlDate = iso ?? '')} />
      </label>
      <label>
        <span>工时 (小时) <em>*</em></span>
        <input class="field wl-modal-hours" type="number" min="0.25" max="24" step="0.25" placeholder="2.5" aria-label="工时(小时)" bind:value={wlHours} disabled={wlBusy} />
      </label>
    </div>
    <label>
      <span>备注</span>
      <input class="field" type="text" maxlength="500" placeholder="做了什么(可选)" aria-label="工时说明" bind:value={wlNote} disabled={wlBusy} />
    </label>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={() => (wlOpen = false)} disabled={wlBusy}>取消</button>
    <button class="btn btn-primary" type="submit" form="work-log-form" disabled={wlBusy}>{wlBusy ? '登记中…' : '补录工时'}</button>
  {/snippet}
</Modal>

{#if !task?.parent_task_id}
  <Modal open={periodEditOpen} title="编辑周期" width={380} onClose={() => (periodEditOpen = false)}>
    <div class="period-modal-body">
      {#if task && task.periods.length}
        <div class="period-modal-current">
          {#each task.periods as p (p.id)}
            <span class={`period-chip ${p.status}`} class:deferred={!!p.deferred_at} title={p.deferred_at ? '已顺延出该周期' : periodStatusText(p.status)}>{p.name}</span>
          {/each}
        </div>
      {/if}
      {#if selectablePeriods.length}
        <div class="period-picker" role="group" aria-label="选择周期">
          {#each selectablePeriods as period (period.id)}
            <label class="period-option">
              <input type="checkbox" bind:group={selectedPeriodIds} value={period.id} disabled={propBusy} />
              {period.name}{period.status === 'closed' ? '（已关闭）' : ''}
            </label>
          {/each}
        </div>
      {:else}
        <EmptyState title="项目暂未创建周期" size="sm" />
      {/if}
    </div>
    {#snippet footer()}
      <button class="btn btn-secondary" type="button" onclick={() => (periodEditOpen = false)} disabled={propBusy}>取消</button>
      {#if canDefer}
        <button class="btn btn-danger" type="button" onclick={deferCurrent} disabled={deferBusy}>{deferBusy ? '顺延中…' : '顺延到下一周期'}</button>
      {/if}
      {#if selectablePeriods.length}
        <button class="btn btn-primary" type="button" onclick={savePeriods} disabled={propBusy}>保存</button>
      {/if}
    {/snippet}
  </Modal>
{/if}

<!-- 文档只读预览：默认点击路径（见 docTitleClick），实现收口在 DocPreviewModal。 -->
<DocPreviewModal doc={previewDoc} projectKey={projectKey} onClose={() => (previewDoc = null)} />

<Modal open={showWikiPicker} title="关联文档" width={520} onClose={() => (showWikiPicker = false)}>
  <div class="wiki-picker">
    <input class="field" type="search" placeholder="搜索本项目文档标题…" aria-label="搜索文档" bind:value={wikiPickerKeyword} />
    <div class="wiki-picker-list">
      {#each wikiCandidates as wiki (wiki.id)}
        <button class="wiki-picker-row" type="button" disabled={wikiBusy} onclick={() => void pickWiki(wiki)}>
          <span class="glyph" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/></svg>
          </span>
          <span class="title" title={wiki.title}>{wiki.title}</span>
          <span class="meta">v{wiki.version} · {fmtTime(wiki.last_modified_at)}</span>
        </button>
      {:else}
        <EmptyState title={wikiPickerKeyword.trim() ? '没有匹配的文档' : '本项目暂无可关联文档'} size="sm" />
      {/each}
    </div>
  </div>
</Modal>

<Modal open={showSubtaskModal} title="添加子任务" width={560} onClose={closeSubtaskModal}>
  <form id="create-subtask-form" class="form-stack" onsubmit={addSubtask}>
    <label>
      <span>名称 <em>*</em></span>
      <input class="field" bind:value={subtaskTitle} maxlength="200" placeholder="输入子任务名称" aria-label="子任务名称" />
    </label>
    <!-- 描述与附件一体(与评论同款):附件宫格内嵌输入框顶部,📎 入口与粘贴上传都在输入框里,
         暂存项创建成功后随子任务上传。提交走弹窗底部按钮,故不传 onSubmit(底栏不渲染提交按钮)。
         label 必须 for 到 textarea:否则附件卡的删除按钮会抢走 label 焦点转发,点卡片=误删第一张附件。 -->
    <label for="subtask-create-desc">
      <span>描述</span>
      <FileComposer
        value={subtaskDescription}
        onchange={(v) => (subtaskDescription = v)}
        inputId="subtask-create-desc"
        rows={4}
        placeholder="补充子任务背景、范围或验收标准；可直接粘贴截图 / 文件作为附件"
        ariaLabel="子任务描述"
        files={subtaskFiles.map((item) => ({ id: item.id, name: item.file.name, size: item.file.size, url: item.previewUrl ?? undefined, mime: item.file.type }))}
        onFiles={addSubtaskFiles}
        onRemoveFile={removeSubtaskFileById}
        onRemoveUpload={() => {}}
        boxed
      />
    </label>
    <div class="subtask-form-row">
      <label>
        <span>类型</span>
        <Dropdown
          value={subtaskType}
          options={taskTypeOptions.map((option) => ({ value: option.value, label: option.label }))}
          ariaLabel="子任务类型"
          class="boxed"
          onselect={(value) => (subtaskType = value)}
        />
      </label>
      <label>
        <span>负责人</span>
        <MemberPicker value={subtaskAssigneeId} {members} onchange={(value) => onSubtaskAssigneeChange(value)} ariaLabel="子任务负责人" class="boxed" />
      </label>
      <label>
        <span>评审人</span>
        <MemberPicker value={subtaskReviewerId} {members} onchange={(value) => (subtaskReviewerId = value)} ariaLabel="子任务评审人" class="boxed" />
      </label>
    </div>
    <div class="subtask-form-row">
      <label>
        <span>开始时间</span>
        <DatePicker
          value={subtaskStartAt}
          ariaLabel="子任务开始时间"
          class="boxed"
          onchange={(iso) => (subtaskStartAt = iso ?? '')}
        />
      </label>
      <label>
        <span>结束时间</span>
        <DatePicker
          value={subtaskDueAt}
          ariaLabel="子任务结束时间"
          class="boxed"
          onchange={(iso) => (subtaskDueAt = iso ?? '')}
        />
      </label>
    </div>
  </form>
  {#snippet footer()}
    <button class="btn btn-secondary" type="button" onclick={closeSubtaskModal} disabled={submitting}>取消</button>
    <button class="btn btn-primary" type="submit" form="create-subtask-form" disabled={submitting}>
      {submitting ? (subtaskUploadPercent !== null ? `上传附件中 ${subtaskUploadPercent}%` : '创建中…') : '创建子任务'}
    </button>
  {/snippet}
</Modal>

<AttachmentPreview item={previewItem} onClose={() => (previewItem = null)} />

<style>
  /* ── 自定义字段 ── */
  .custom-field-panel .props { gap: 10px; }
  .cf-required { color: var(--color-danger); font-style: normal; margin-left: 2px; }
  .cf-multi { display: flex; flex-wrap: wrap; gap: 6px; }
  .cf-check { display: inline-flex; align-items: center; gap: 4px; font-size: 12px; color: var(--color-text-secondary); cursor: pointer; }
  .cf-check input { width: auto; margin: 0; }

  /* 字段名长度不定，label 不再定宽 48px（那是给「状态/负责人」这类 2~3 字属性用的）。
     这里让它按内容伸缩、不换行，长名被省略号截断（全名挂 title 上）。 */
  .custom-field-panel .prop-label {
    flex: none; width: auto; max-width: 96px;
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
  }
  /* 输入框参照「预估工时」(.prop-hours)：定宽、不撑满整行 */
  .cf-text { width: 140px; }
  .cf-number { width: 88px; text-align: right; font-variant-numeric: tabular-nums; }

  .task-page { display: grid; gap: 18px; }
  /* 头部与双栏同款网格:标题/元信息占左栏(与 main 同宽),右侧留白对齐侧栏。 */
  .task-header { display: grid; grid-template-columns: minmax(0, 1fr) 300px; gap: 10px 28px; align-items: start; }
  .title-row { display: flex; align-items: flex-start; gap: 12px; grid-column: 1; grid-row: 1; }
  .header-actions { display: flex; gap: 8px; grid-column: 2; grid-row: 1; justify-content: flex-end; }
  .meta-row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 16px; font-size: 13px; color: var(--color-text-muted); grid-column: 1; grid-row: 2; }

  /* ── 面包屑与头部 ── */
  .breadcrumb { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--color-text-muted); }
  .breadcrumb a { color: var(--color-text-muted); }
  .breadcrumb a:hover { color: var(--color-text); text-decoration: none; }
  .task-title-input {
    flex: 1; min-width: 0; box-sizing: border-box;
    margin: 0; padding: 2px 6px;
    border: 1px solid transparent; border-radius: var(--radius-sm);
    background: transparent; text-align: left;
    font-family: inherit; font-size: 22px; font-weight: 600; line-height: 1.35;
    color: var(--color-text); cursor: text;
    transition: background-color var(--transition-fast), border-color var(--transition-fast);
  }
  .task-title-input::placeholder { color: var(--color-text-muted); font-weight: 400; }
  .task-title-input:hover { background: var(--color-hover); border-color: var(--color-border-weak); }
  .task-title-input:focus { background: var(--color-surface-sunken); border-color: var(--color-border); outline: none; }
  /* icon-btn / icon-button / as-button / ghost / period-cancel / add-link 已迁移到全局 btn-* */
  /* defer-link 已迁移到 btn-danger */
  .meta-item { display: inline-flex; align-items: center; gap: 6px; }
  .meta-item .name { color: var(--color-text-secondary); }
  .meta-item.overdue { color: var(--color-danger); font-weight: 500; }
  .mono { font-family: var(--font-mono); }
  .status-pill { display: inline-flex; align-items: center; gap: 7px; padding: 2px 10px; border-radius: 999px; font-size: 12px; }
  .status-pill::before { content: none; }
  .status-pill .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--color-text-muted); }
  .status-pill.cat-todo { background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); }
  .status-pill.cat-todo .dot { background: var(--color-warning); }
  .status-pill.cat-done { background: color-mix(in srgb, var(--color-success) 12%, transparent); color: var(--color-success); }
  .status-pill.cat-done .dot { background: var(--color-success); }
  .status-pill.cat-active { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  .status-pill.cat-active .dot { background: var(--color-primary); }
  .status-pill.cat-review { background: color-mix(in srgb, var(--status-review) 15%, transparent); color: var(--status-review); }
  .status-pill.cat-review .dot { background: var(--status-review); }
  .status-pill.cat-canceled { background: color-mix(in srgb, var(--color-danger) 12%, transparent); color: var(--color-danger); }
  .status-pill.cat-canceled .dot { background: var(--color-danger); }

  /* ── 双栏布局 ── */
  .layout { display: grid; grid-template-columns: minmax(0, 1fr) 300px; gap: 28px; align-items: start; }

  /* ── 主栏区块 ── */
  .block { padding: 18px 0; border-top: 1px solid var(--color-border-weak); }
  .block:first-child { border-top: 0; padding-top: 0; }
  .block-head { display: flex; align-items: baseline; gap: 8px; margin-bottom: 12px; }
  .block-head h2 { font-size: 13px; font-weight: 600; color: var(--color-text-secondary); letter-spacing: 0.02em; }
  .block-head .count { font-size: 12px; color: var(--color-text-muted); font-family: var(--font-mono); }
  .block-head .spacer { flex: 1; }
  /* 虚线加号入口按钮(上传附件 / 关联文档 / 新建子任务 / 补录工时 / 关联),与 Dropdown 的
     `.dd-trigger.ghost`(「添加依赖 / 设为子任务」)是同一套入口语言,度量必须一致。

     ⚠️ 档位是 **侧栏 30px 档**,不是主内容区的 36px 档。依据:侧栏里 4 个控件的**包裹层**上都写着
        `min-height: 30px` —— `.dep-add-inline` / `.dep-add` / `.prop-status-dropdown` / `.prop-date-picker`。
        实测渲染高度是 **32.75px**(30 的 min-height 被 12.5px 字号 × 行高 1.5 的内容顶开了)。

     ⚠️ 实测配方:min-height 30px + padding 6px 10px + font-size 12.5px + **span 的 line-height 1.5**
        => 32.75px,与「添加依赖 / 设为子任务」逐像素相同。
        若把 span 的 line-height 写回 1,高度掉到 30px,又和它们差 2.75px。

     ⚠️⚠️ 量这类「高度被祖先包裹层覆盖」的控件时,复刻页**必须把包裹层一起搭出来**。
        2026-10-01 我只复刻了按钮本体、漏了 `.dep-add-inline`,于是把基准量成了 Dropdown 默认的
        36px,把整组入口都提大了一圈 —— 用户直接看出「太大了」。 */
  .ghost-add {
    display: inline-flex; align-items: center; justify-content: center; gap: 8px;
    min-height: 30px; padding: 6px 10px;
    border: 1px dashed var(--color-border); border-radius: var(--radius-md);
    background: transparent; color: var(--color-text-muted);
    font-size: 12.5px; line-height: 1; cursor: pointer;
    white-space: nowrap;
    transition: color var(--transition-fast), border-color var(--transition-fast), background-color var(--transition-fast);
  }
  .ghost-add svg { width: 14px; height: 14px; flex: none; display: block; }
  /* line-height 必须是 1.5(继承 body),不能写 1 —— Dropdown 的 .picker-label 用的是继承来的 1.5,
     两边行盒高度才一样。写 1 会让整组入口矮 2.75px。 */
  .ghost-add span { display: inline-flex; align-items: center; line-height: 1.5; }
  .ghost-add:hover:not(:disabled) { color: var(--color-primary-strong); border-color: var(--color-primary); background: var(--color-surface); }
  .ghost-add:disabled { opacity: 0.55; cursor: not-allowed; }

  /* 这里原有 .ghost(虚线框 / radius-sm)已删:1923 行的注释早就写着它迁到全局 btn-* 了,
     但规则一直留着,全页零引用(裸类选择器被动态类名掩护,所以 css_unused_selector 不报)。 */

  .desc-field {
    border: 1px solid transparent; border-radius: var(--radius-md);
    padding: 6px 12px;
    max-height: 300px; overflow-y: auto;
    transition: background-color var(--transition-fast), border-color var(--transition-fast), box-shadow var(--transition-fast);
  }
  .desc-editor {
    display: block; width: 100%; box-sizing: border-box; overflow: hidden;
    margin: 0; padding: 0;
    border: 0; border-radius: 0; background: transparent; resize: none;
    color: var(--color-text-secondary); font: inherit; font-size: 14px; line-height: 1.7;
    white-space: pre-wrap; text-align: left; cursor: text;
  }
  .desc-editor::placeholder { color: var(--color-text-muted); }
  .desc-field:hover { background: var(--color-hover); border-color: var(--color-border-weak); }
  .desc-field.focused { background: var(--color-surface-sunken); border-color: var(--color-primary); box-shadow: var(--color-focus-ring); }
  .desc-editor:focus { outline: none; box-shadow: none; }

  .subtask-list { display: grid; }
  .subtask { display: flex; align-items: center; gap: 10px; padding: 7px 8px; margin: 0 -8px; border-radius: var(--radius-sm); font-size: 13px; }
  .subtask:hover { background: var(--color-hover); }
  .subtask .checkbox { width: 16px; height: 16px; padding: 0; border-radius: 4px; border: 1.5px solid var(--color-text-muted); display: inline-flex; align-items: center; justify-content: center; color: #fff; font-size: 10px; flex: none; background: transparent; line-height: 1; }
  .subtask .checkbox.checked { background: var(--color-success); border-color: var(--color-success); }
  .subtask .checkbox:not(:disabled) { cursor: pointer; transition: border-color var(--transition-fast), background-color var(--transition-fast); }
  .subtask .checkbox:not(:disabled):hover { border-color: var(--color-success); }
  .subtask .checkbox:disabled { opacity: 0.5; cursor: default; }
  .subtask .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text); text-decoration: none; }
  .subtask:hover .title { color: var(--color-primary); }
  .subtask.done .title { color: var(--color-text-muted); text-decoration: line-through; }
  .subtask .status-name { font-size: 12px; color: var(--color-text-muted); flex: none; }
  .subtask .resolution-badge { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; padding: 1px 8px; border-radius: 999px; flex: none; color: var(--color-text-secondary); background: var(--color-surface-sunken); }
  /* 关闭结论色点:侧栏下拉(触发框+选项)与子任务结论徽章共用 */
  .resolution-choice { display: inline-flex; align-items: center; gap: 6px; }
  .resolution-choice .dot, .resolution-badge .dot { width: 7px; height: 7px; border-radius: 50%; flex: none; }
  .subtask-status-dropdown { flex: none; max-width: 140px; }
  .subtask-status-dropdown :global(.dd-trigger) { font-size: 12px; min-height: 0; padding: 0; background: transparent; border-color: transparent; }
  .subtask-status-dropdown :global(.dd-trigger:hover), .subtask-status-dropdown :global(.dd-trigger.open) { background: transparent; border-color: transparent; }
  .subtask-status-dropdown { max-width: none; }

  /* ── 关联文档 ── */
  .wiki-link-list { display: grid; }
  .mention-hint { margin: 0 0 8px; font-size: 12px; color: var(--color-text-muted); }
  .wiki-link-row { display: flex; align-items: center; gap: 10px; padding: 7px 8px; margin: 0 -8px; border-radius: var(--radius-sm); font-size: 13px; }
  .wiki-link-row:hover { background: var(--color-hover); }
  .wiki-link-row .glyph { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .wiki-link-row .glyph svg { width: 15px; height: 15px; }
  .wiki-link-row .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text); text-decoration: none; }
  .wiki-link-row:hover .title { color: var(--color-primary); }
  .wiki-link-row .meta { flex: none; font-size: 12px; color: var(--color-text-muted); }
  .wiki-picker { display: grid; gap: 10px; }
  .wiki-picker-list { display: grid; max-height: 320px; overflow-y: auto; }
  .wiki-picker-row { display: flex; align-items: center; gap: 10px; width: 100%; padding: 8px; border: 0; border-radius: var(--radius-sm); background: transparent; font: inherit; font-size: 13px; text-align: left; cursor: pointer; }
  .wiki-picker-row:hover:not(:disabled) { background: var(--color-hover); }
  .wiki-picker-row:disabled { opacity: 0.6; cursor: default; }
  .wiki-picker-row .glyph { flex: none; display: inline-flex; color: var(--color-text-muted); }
  .wiki-picker-row .glyph svg { width: 15px; height: 15px; }
  .wiki-picker-row .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .wiki-picker-row .meta { flex: none; font-size: 12px; color: var(--color-text-muted); }

  /* ── 附件统一行列表(紧凑列表):小缩略图/类型徽标 + 行内进度 ── */
  .file-list { display: grid; gap: 6px; margin-bottom: 10px; }
  .file-row { display: flex; align-items: center; gap: 10px; padding: 6px 8px; background: var(--color-surface-sunken); border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); font-size: 13px; transition: border-color var(--transition-fast); }
  .file-row:hover { border-color: var(--color-border); }
  .file-row.failed { border-color: color-mix(in srgb, var(--color-danger) 55%, transparent); }
  .row-thumb { flex: none; display: inline-flex; align-items: center; justify-content: center; width: 44px; height: 33px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-sm); background: var(--color-surface-raised); overflow: hidden; }
  .row-thumb img { display: block; width: 100%; height: 100%; object-fit: cover; }
  .ext-badge { padding: 1px 5px; border-radius: var(--radius-sm); background: var(--color-primary-soft); color: var(--color-primary-strong); font: 600 9.5px var(--font-mono); letter-spacing: 0.05em; }
  .ext-badge.danger { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); }
  .row-main { display: grid; gap: 4px; flex: 1; min-width: 0; }
  .row-line { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .file-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* 统一文件名样式:文字默认无颜色,hover 统一高亮表示可点击 */
  .file-title .file-name {
    display: inline; padding: 0; border: 0; background: none;
    font: inherit; color: var(--color-text); text-align: left; text-decoration: none;
    cursor: pointer;
  }
  .file-title .file-name:hover { color: var(--color-primary-strong); text-decoration: none; }
  .file-title .file-name:disabled { cursor: default; color: var(--color-text-muted); }
  /* 类型着色仅作用于图标徽标,文件名不随类型变色 */
  .ext-badge.kind-image { background: color-mix(in srgb, var(--color-success) 14%, transparent); color: var(--color-success); }
  .ext-badge.kind-markdown { background: color-mix(in srgb, var(--color-primary) 14%, transparent); color: var(--color-primary-strong); }
  .ext-badge.kind-code { background: color-mix(in srgb, var(--type-design) 14%, transparent); color: var(--type-design); }
  .ext-badge.kind-archive { background: color-mix(in srgb, var(--color-warning) 14%, transparent); color: var(--color-warning); }
  .ext-badge.kind-document { background: color-mix(in srgb, var(--type-teal) 14%, transparent); color: var(--type-teal); }
  .ext-badge.kind-text { background: var(--color-hover); color: var(--color-text-muted); }
  .ext-badge.kind-other { background: var(--color-hover); color: var(--color-text-secondary); }
  .row-line small { flex: none; color: var(--color-text-muted); font-size: 11.5px; font-family: var(--font-mono); }
  .row-line .state { margin-left: auto; color: var(--color-primary-strong); }
  .row-line .row-error { margin-left: auto; color: var(--color-danger); font-family: var(--font-ui); }
  .row-bar { display: block; height: 3px; border-radius: 2px; background: var(--color-border-weak); overflow: hidden; }
  .row-bar i { display: block; height: 100%; border-radius: inherit; background: var(--color-primary); transition: width 150ms ease; }
  .row-actions { flex: none; display: inline-flex; align-items: center; gap: 4px; opacity: 0; transition: opacity var(--transition-fast); }
  .file-row:hover .row-actions, .file-row:focus-within .row-actions, .row-actions.live { opacity: 1; }
  .row-chip { padding: 2px 9px; border: 1px solid var(--color-border); border-radius: var(--radius-sm); background: transparent; color: var(--color-text-secondary); font-size: 11.5px; cursor: pointer; }
  .row-chip:hover { border-color: var(--color-border-strong); color: var(--color-text); }
  .row-chip.danger:hover { border-color: var(--color-danger); color: var(--color-danger); }

  /* ── 活动流 ── */
  .tabs { display: flex; gap: 4px; margin-bottom: 14px; border-bottom: 1px solid var(--color-border-weak); }
  .tab { padding: 6px 12px 8px; border: 0; border-bottom: 2px solid transparent; margin-bottom: -1px; background: transparent; color: var(--color-text-muted); font-size: 13px; border-radius: var(--radius-sm) var(--radius-sm) 0 0; cursor: pointer; }
  .tab:hover { color: var(--color-text-secondary); }
  .tab.active { color: var(--color-text); border-bottom-color: var(--color-text); font-weight: 500; }
  .tab .n { font-size: 11px; color: var(--color-text-muted); margin-left: 4px; font-family: var(--font-mono); }
  .composer { margin-bottom: 18px; }
  .comment-files { margin-top: 8px; }
  .desc-attachments { margin-top: 10px; min-width: 0; }
  .feed { position: relative; display: grid; gap: 2px; }
  .feed-expand { 
    display: block; width: 100%; margin-top: 10px; padding: 8px;
    border: 1px dashed var(--color-border); border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); font-size: 12.5px; cursor: pointer;
    transition: color var(--transition-fast), border-color var(--transition-fast);
  }
  .feed-expand:hover { color: var(--color-primary-strong); border-color: var(--color-primary); }
  .event { display: flex; gap: 14px; padding: 9px 8px; margin: 0 -8px; border-radius: var(--radius-sm); }
  .event:hover { background: var(--color-hover); }
  /* 助手端带 `?comment=<id>` 跳进来时，把那一条标出来（左侧一道主色竖线）。 */
  .event.focused { background: color-mix(in srgb, var(--color-primary) 12%, transparent); box-shadow: inset 3px 0 0 var(--color-primary); }
  .event .rail { flex: none; display: inline-flex; align-items: flex-start; justify-content: center; width: 26px; }
  .event .glyph { flex: none; width: 26px; height: 26px; border-radius: 50%; display: inline-flex; align-items: center; justify-content: center; font-size: 12px; background: var(--color-hover); color: var(--color-text-muted); overflow: hidden; }
  .event .glyph.comment-glyph { background: transparent; overflow: visible; }
  .event .glyph.change-glyph { background: var(--color-primary-soft); color: var(--color-primary-strong); }
  /* 变更记录里的图标统一固定尺寸，避免 SVG 按 24px 视框默认渲染导致比评论头像偏大 */
  .event .glyph.change-glyph svg { width: 15px; height: 15px; }
  .event .body { flex: 1; min-width: 0; font-size: 13px; }
  .event .head { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .event .head strong { font-weight: 500; color: var(--color-text-secondary); flex: none; }
  .event .head .event-text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text-secondary); }
  .event .head .event-link { text-decoration: none; }
  .event .head .event-link:hover { color: var(--color-primary); text-decoration: underline; }
  .event .head time { font-size: 12px; color: var(--color-text-muted); flex: none; }
  .event .head .head-meta { margin-left: auto; display: inline-flex; align-items: center; gap: 6px; flex: none; }
  .event .head .tag { flex: none; font-size: 11px; padding: 1px 7px; border-radius: 999px; border: 1px solid var(--color-border); color: var(--color-text-muted); }
  .event .head .tag.tag-change { border-color: var(--color-primary); color: var(--color-primary-strong); }
  .event .content { margin: 4px 0 0; white-space: pre-wrap; color: var(--color-text-secondary); line-height: 1.6; }
  .event .content :global(.mention) { padding: 0 2px; border-radius: var(--radius-sm); background: var(--color-primary-soft); color: var(--color-primary-strong); font-weight: 500; }
  .event .detail { display: grid; gap: 3px; margin-top: 6px; width: fit-content; max-width: 100%; padding: 6px 10px; border-radius: var(--radius-sm); background: var(--color-surface-sunken); font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }
  .event .detail b { color: var(--color-text-secondary); font-weight: 500; }
  .event .detail b::after { content: '：'; }

  /* ── 侧栏面板 ── */
  .panel { border-top: 1px solid var(--color-border-weak); }
  .panel:first-child { border-top: 0; }
  .panel + .panel { margin-top: 0; }
  .panel-title { display: flex; align-items: center; gap: 6px; padding: 10px 0; font-size: 12px; font-weight: 500; color: var(--color-text-muted); letter-spacing: 0.04em; text-transform: uppercase; }
  .dep-count { margin-left: auto; color: var(--color-warning); font-size: 12px; font-family: var(--font-mono); cursor: help; }
  .props { display: grid; }
  .prop { display: flex; align-items: center; gap: 10px; padding: 6px 10px; margin: 0 -10px; border-radius: var(--radius-sm); font-size: 13px; }
  .prop:hover { background: var(--color-hover); }
  .prop-label { flex: none; width: 52px; white-space: nowrap; color: var(--color-text-muted); font-size: 12px; }
  .prop-value { flex: 1; min-width: 0; display: inline-flex; align-items: center; justify-content: flex-end; gap: 6px; }
  .prop-muted { color: var(--color-text-muted); font-size: 12px; }
  /* 周期行：只读展示（chips / 未关联）+ 编辑按钮 → 弹窗（见文末 `periodEditOpen` Modal）。 */
  .prop-periods .prop-value { justify-content: flex-end; flex-wrap: wrap; }
  .period-chips { display: inline-flex; gap: 4px; flex: 1; min-width: 0; justify-content: flex-end; flex-wrap: wrap; }
  .prop-edit-btn { font-size: 11px; color: var(--color-primary); background: none; border: 0; cursor: pointer; padding: 2px 6px; border-radius: 4px; flex: none; }
  .prop-edit-btn:hover { background: var(--color-primary-soft); }
  .prop-status-dropdown { flex: none; min-width: 0; max-width: 100%; }
  .prop-status-dropdown :global(.dd-trigger) { min-height: 30px; }
  .prop-date-picker { flex: none; min-width: 0; max-width: 100%; }
  .prop-date-picker :global(.dp-trigger) { min-height: 30px; }
  .prop-hours { width: 88px; text-align: right; font-variant-numeric: tabular-nums; }
  .wl-total { margin-left: auto; font-size: 12px; font-weight: 400; color: var(--color-text); letter-spacing: 0; text-transform: none; font-variant-numeric: tabular-nums; cursor: help; }
  .wl-list { display: grid; gap: 2px; padding-bottom: 8px; }
  .wl-row { display: flex; align-items: baseline; gap: 8px; font-size: 12px; padding: 3px 0; }
  .wl-date { color: var(--color-text-muted); font-variant-numeric: tabular-nums; flex: none; }
  .wl-hours { color: var(--color-primary); font-variant-numeric: tabular-nums; flex: none; }
  .wl-user { color: var(--color-text-muted); flex: none; }
  .wl-note { color: var(--color-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  /* ⚠️ 不要再写 min-height —— 之前这里的 30px 覆盖了 .ghost-add 的高度,
     让「补录工时」成了第三个高度档(26/30/36)。撑满宽度就够了。 */
  .wl-add { width: 100%; justify-content: center; margin: 6px 0 10px; }
  .wl-modal-row { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .wl-modal-hours { text-align: right; font-variant-numeric: tabular-nums; }
  .prop-value.wrap { flex-wrap: wrap; gap: 6px; padding: 2px 0 6px; justify-content: flex-start; }
  .prop .field.flat { width: 100%; min-width: 0; }
  /* 周期 chips：带状态色（active 主色 / closed 置灰 / deferred 警示线）。 */
  .period-chip { display: inline-flex; align-items: center; padding: 2px 8px; border-radius: 999px; font-size: 12px; background: var(--color-hover); color: var(--color-text-secondary); }
  .period-chip.active { color: var(--status-active); }
  .period-chip.closed { color: var(--color-text-muted); opacity: 0.75; }
  .period-chip.deferred { color: var(--color-warning); text-decoration: line-through; }
  /* 周期编辑弹窗（`periodEditOpen` Modal）：当前关联预览 + 多选勾选区。 */
  .period-modal-body { display: grid; gap: 12px; }
  .period-modal-current { display: flex; flex-wrap: wrap; gap: 6px; }
  .period-picker { display: grid; gap: 6px; }
  .period-option { display: flex; align-items: center; gap: 6px; font-size: 13px; }

  .dep-list { padding: 8px 10px; margin: 0 -10px; display: grid; gap: 8px; }
  .dep-group { display: grid; gap: 4px; min-width: 0; }
  .dep-dir { color: var(--color-text-muted); font-size: 12px; }
  .dep-row { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .dep-row > a { display: grid; grid-template-columns: 86px minmax(0, 1fr); grid-template-rows: auto auto; align-items: center; gap: 2px 8px; flex: 1; min-width: 0; color: var(--color-text); text-decoration: none; font-size: 13px; }
  .dep-row > a code { font-family: var(--font-mono); font-size: 11px; color: var(--color-primary-strong); }
  .dep-row .dep-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text-muted); font-size: 12px; }
  .dep-row .dep-status { grid-column: 2; font-style: normal; font-size: 11px; font-weight: 400; }
  .dep-status.cat-todo { color: var(--color-warning); }
  .dep-status.cat-active { color: var(--color-primary-strong); }
  .dep-status.cat-done { color: var(--color-success); }
  .dep-status.cat-review { color: var(--status-review); }
  .dep-status.cat-canceled { color: var(--color-danger); }
  .dep-row a.done { opacity: 0.55; }
  .dep-add { padding: 0 10px 14px; }
  .dep-add :global(.dd-trigger) { width: 100%; min-height: 30px; margin: 8px 0 4px; }
  .dep-add-inline { padding: 6px 0; }
  .dep-add-inline :global(.dd-trigger) { width: 100%; min-height: 30px; margin: 8px 0 4px; }
  .panel-ghost { width: calc(100% - 20px); margin: 4px 10px 12px; justify-content: center; margin-top: 10px; }

  /* ── 子任务弹窗 ── */
  .form-stack label > span { color: var(--color-text-secondary); font-size: 13px; font-weight: 500; }
  .form-stack em { color: var(--color-danger); font-style: normal; }
  .form-stack input { width: 100%; min-width: 0; }

  .form-stack :global(.dd-trigger) { width: 100%; min-width: 0; }
  /* 自定义字段下拉：不撑满整行，宽度跟随内容（对齐面板内其他 prop） */
  .cf-field-dropdown { flex: none; min-width: 0; max-width: 100%; }
  .subtask-form-row { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .subtask-form-row :global(.dd-trigger), .subtask-form-row :global(.dp-trigger) { width: 100%; min-width: 0; }

  .state-box { display: grid; place-items: center; gap: 12px; min-height: 220px; }
  .error-state { color: var(--color-danger); }
  @media (max-width: 900px) {
    .layout { grid-template-columns: 1fr; }
    .task-header { grid-template-columns: 1fr; gap: 8px; }
    .title-row { grid-column: 1; grid-row: 1; }
    .header-actions { grid-column: 1; grid-row: 2; justify-content: flex-start; }
    .meta-row { grid-column: 1; grid-row: 3; }
  }
  @media (max-width: 560px) {
    .title-row { flex-direction: column; }
    .header-actions { justify-content: flex-start; }
    .subtask-form-row { grid-template-columns: 1fr; }
  }

  /* ── 交接单 ── */
  .handover-list { display: flex; flex-direction: column; gap: 6px; }
  .handover-row { display: flex; align-items: center; gap: 8px; font-size: 13px; min-width: 0; }
  .handover-row .round { flex: none; font-family: var(--font-mono); font-size: 12px; color: var(--color-text-muted); }
  .handover-row .title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-primary-strong); text-decoration: none; }
  .handover-row .title:hover { text-decoration: underline; }
  .handover-row .title.muted { color: var(--color-text-muted); }
  .handover-row .meta { flex: none; font-size: 11px; color: var(--color-text-muted); }
  .ho-badge { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 999px; font-weight: 500; }
  .ho-badge.idle  { background: var(--color-surface-sunken); color: var(--color-text-muted); }
  .ho-badge.doing { background: color-mix(in srgb, var(--color-primary) 14%, transparent); color: var(--color-primary-strong); }
  .ho-badge.ok    { background: color-mix(in srgb, var(--color-success) 16%, transparent); color: var(--color-success); }
  .ho-badge.warn  { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
  .handover-hint { margin: 10px 0 0; font-size: 12px; color: var(--color-text-muted); }
  /* 门②评审增强:交接单区顶部的质量信号条。未关闭 >0 时该项标警示色,其余保持中性。 */
  .gate-quality { margin: 0 0 10px; font-size: 12px; color: var(--color-text-muted); display: flex; flex-wrap: wrap; gap: 6px; }
  .gate-quality .sep { opacity: 0.5; }
  .gate-quality .warn { color: var(--color-danger); font-weight: 500; }
</style>
