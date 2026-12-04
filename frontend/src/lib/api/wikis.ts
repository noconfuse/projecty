import { apiGet, apiPost, apiPatch, apiDelete, apiUpload, apiDownload } from './client';
import { DOWNLOAD_TIMEOUT_MS } from './requestCore';

export type WikiScope = 'project' | 'global' | 'department';
export type WikiKind = 'markdown';
/**
 * 可见范围。**三档之间是包含关系**,不是三个独立开关:
 * - `private`  个人文档仅创建者 / 部门文档按部门结构;
 * - `public`   **登录用户**全员可读（界面档位名:「系统内公开」）;
 * - `internet` **公网公开**:任何人可读,含没有账号的人（界面档位名:「公开可访问」）。
 *
 * 仅 scope='global' 与 'department' 有意义 —— 项目文档的权限来自项目成员,后端强制 private。
 * ⚠️ `public` 是「登录用户全员」,**不是**公网,别把这两个搞混。
 * ⚠️ 界面档位名 2026-10-08 精简过（「系统内公开」/「公开可访问」）—— 改名字时**连
 *    `+page.svelte` 的 `VISIBILITY_OPTIONS` / `VISIBILITY_TOAST` / `visibilityHint` 三处一起改**,
 *    否则档位名和它下面那句说明会自相矛盾。
 */
export type WikiVisibility = 'private' | 'public' | 'internet';

export type WikiView = {
  id: string;
  scope: WikiScope;
  scope_id: string | null;
  /** scope='department' 时的部门名(列表/详情填充,创建响应为 null) */
  scope_name: string | null;
  visibility: WikiVisibility;
  kind: WikiKind;
  title: string;
  slug: string | null;
  content_ast: unknown | null;
  version: number;
  last_modified_by: string | null;
  last_modified_at: string;
  created_by: string;
  created_at: string;
  /** 文档所在目录 id;不归任何目录时为 null(会平铺在所属分组下) */
  folder_id: string | null;
  /**
   * 当前用户能否改这篇文档(移动 / 改名 / 编辑正文)。
   *
   * 服务端按 `check_permission(Write)` 算好下发 —— **前端算不出来**:
   * 除了创建者和超管,还有用户级授权、部门继承授权、项目角色三条路径,
   * 都只在服务端可见。侧栏靠它决定「这篇能不能拖」。
   */
  can_write: boolean;
  /**
   * 是不是**随二进制内置**的只读内容（产品使用手册）。
   *
   * 手册的 `scope` 是 `global`（=「个人」那个 scope），所以**只看 `scope` 会把它当成
   * 用户的个人文档** —— 侧栏挂在「个人文档」分组下、首页标成「个人」。要分栏就得看这个。
   */
  is_builtin: boolean;
};

export type WikiDetailView = WikiView & {
  crdt_state: number[] | null;
  state_vector: number[] | null;
  /** markdown 原文: content_ast 是有损派生视图, 播种/展示须用原文 */
  markdown: string;
};

export type WikiVersionView = {
  id: string;
  wiki_id: string;
  version_number: number;
  kind: 'auto_snapshot' | 'bookmark' | 'rollback';
  commit_message: string | null;
  created_by: string;
  /** 修改人显示名。后端解析 —— 普通用户拉不到用户列表（`list_users` 要管理员），前端换不出来。 */
  created_by_name: string;
  created_at: string;
  /**
   * 这一版正文的来源（三值，别只看「有没有原文」）：
   * - `snapshot`：存快照时就有 markdown 原文，准确；
   * - `reconstructed`：`markdown_snapshot` 那一列 2026-09-20 才加、没回填，只能从 AST 重建，
   *   **有损**（丢行内格式 / 表格 / 图片）⇒ 拿它比对出来的差异会偏大，界面上要标出来；
   * - `empty`：原文为空**且**结构化内容也是空的 —— 这一版本来就是空的，不是重建丢的。
   *   跟 `reconstructed` 分开是因为「空版本 vs 之后有内容的版本」差异是准的，不该提示偏大。
   */
  content_source: 'snapshot' | 'reconstructed' | 'empty';
  /**
   * 该版正文（markdown）。**只有 `listVersions(..., { withContent: true })` 才返回**，
   * 否则是 undefined。版本历史用它算「相对上一版改了多少行」。
   */
  markdown?: string;
  /**
   * 该版正文的**逐行作者**（RLE：`{v,hash,runs:[{u,t,n}]}`），与 `markdown` 的行一一对应。
   * 同样只有 `withContent` 时才返回，且只在 `content_source === 'snapshot'` 时有值。
   *
   * ⚠️ 只有**本功能上线之后**产生的版本才有值 —— 快照存的是纯文本、文本里没有作者，
   *    旧的版本补不回来。解码见 `$lib/features/wiki/version-change-authors.ts`。
   */
  line_authors?: {
    v: number;
    hash: string;
    runs: { u: string | null; t: number | null; n: number }[];
  };
  /** `line_authors` 里出现的用户 id → 显示名。后端解析 —— 普通用户拉不到用户列表。 */
  author_names?: Record<string, string>;
};

export type RestoreResult = {
  wiki_id: string;
  new_version: number;
  crdt_state: number[];
  state_vector: number[];
  content_ast: unknown;
  /** 回滚后的 markdown 原文: 前端用它重灌编辑器 (content_ast 是有损派生视图) */
  markdown: string;
};

// ---------- CRUD ----------

export function listWikis(scope: WikiScope, scopeId?: string | null) {
  const qs = new URLSearchParams({ scope });
  if (scopeId) qs.set('scope_id', scopeId);
  return apiGet<WikiView[]>(`/wikis?${qs.toString()}`);
}

/**
 * 反向链接（docs/15 §8）：哪些文档引用了这篇。
 *
 * ⚠️ 后端会**逐个来源文档做读权限校验** —— 你看不见的文档不会出现在这里，
 * 所以「条数为 0」既可能是真没人引用，也可能是引用了但你没权限看（后端不区分，故意如此）。
 */
export interface BacklinkView {
  source_wiki_id: string;
  title: string;
  scope: WikiScope;
  scope_id: string | null;
  last_modified_at: string;
}

export function listBacklinks(id: string) {
  return apiGet<BacklinkView[]>(`/wikis/${id}/backlinks`);
}

export function getWiki(id: string) {
  return apiGet<WikiDetailView>(`/wikis/${id}`);
}

/**
 * 公开手册的一页（**不要求登录**）。
 *
 * 服务端只返回内置手册页（判据 `wikis.builtin_key` 非空），个人 / 部门 / 项目文档
 * 一篇都读不到 —— 所以这里**没有** `scope` / `can_write` 那套字段，只有正文。
 */
export type PublicManualPage = {
  id: string;
  title: string;
  content: string;
};

/** 拉取公开手册的全部页面（按侧栏同序）。这是唯一一个不需要登录的知识库读取接口。 */
export function fetchPublicManual() {
  return apiGet<PublicManualPage[]>('/wiki/public/manual');
}

export function createWiki(data: {
  scope: WikiScope;
  /** scope='project' 时必填(项目 id);scope='department' 时必填(自己所属部门 id);scope='global' 时省略 */
  scope_id?: string;
  title: string;
  kind?: WikiKind;
  source?: string;
  /** 仅 scope='global' / 'department' 有意义,默认 private */
  visibility?: WikiVisibility;
  /** 可选:放到哪个目录下;目录 scope 必须与文档 scope 一致 */
  folder_id?: string | null;
}) {
  return apiPost<WikiDetailView>('/wikis', { kind: 'markdown', ...data });
}

// ---------- 文档级授权(全局知识库) ----------

export type WikiGrantView = {
  id: string;
  wiki_id: string;
  grantee_type: 'user' | 'department';
  grantee_id: string;
  grantee_name: string;
  perm: 'read' | 'write';
  created_at: string;
  /**
   * 这条授权来自哪一层:
   * - `doc`    文档自己的授权 —— 可以在这里收回;
   * - `folder` 从**所在目录**继承来的 —— 只能去目录上改,所以不显示「收回」。
   *
   * 后端 `list_grants` 会把继承来的那些一起返回。不返回的话,抽屉里显示「已授权 0 项」
   * 而别人却能读,看起来就像权限系统坏了。
   */
  source: 'doc' | 'folder';
};

export function listGrants(wikiId: string) {
  return apiGet<WikiGrantView[]>(`/wikis/${wikiId}/grants`);
}

export function addGrant(
  wikiId: string,
  data: { grantee_type: 'user' | 'department'; account?: string; department_id?: string; perm: 'read' | 'write' },
) {
  return apiPost<WikiGrantView>(`/wikis/${wikiId}/grants`, data);
}

export function revokeGrant(wikiId: string, grantId: string) {
  return apiPost<null>(`/wikis/${wikiId}/grants/${grantId}/revoke`, {});
}

export function updateWiki(id: string, data: {
  title?: string;
  visibility?: WikiVisibility;
  /**
   * 移动文档到别的目录。**三态**(后端 `UpdateWikiInput` 用 `double_option` 区分):
   *  - 字段缺席 → 不动
   *  - `null`   → 移出目录(回到所属分组下平铺)
   *  - 给 id    → 移入该目录(目录的 scope/scope_id 必须与文档一致,后端会校验)
   */
  folder_id?: string | null;
}) {
  return apiPatch<WikiView>(`/wikis/${id}`, data);
}

export function updateWikiContent(id: string, source: string) {
  return apiPatch<WikiDetailView>(`/wikis/${id}/content`, { source });
}

// ---------- 行内批注（标注浮层） ----------

export type WikiAnnotation = {
  id: string;
  wiki_id: string;
  from_pos: number;
  to_pos: number;
  /** 选中文本冗余:position 漂移时按它搜索回退 */
  anchor_text: string;
  body: string;
  author_id: string;
  author_name: string | null;
  created_at: string;
  resolved_at: string | null;
};

export function listWikiAnnotations(wikiId: string) {
  return apiGet<WikiAnnotation[]>(`/wikis/${wikiId}/annotations`);
}

export function createWikiAnnotation(
  wikiId: string,
  data: { from_pos: number; to_pos: number; anchor_text: string; body: string },
) {
  return apiPost<WikiAnnotation>(`/wikis/${wikiId}/annotations`, data);
}

export function resolveWikiAnnotation(annotationId: string, resolved: boolean) {
  return apiPost<WikiAnnotation>(`/annotations/${annotationId}/resolve`, { resolved });
}

export function deleteWikiAnnotation(annotationId: string) {
  return apiDelete<null>(`/annotations/${annotationId}`);
}

// ---------- 图床 ----------

export type WikiImageView = {
  file_id: string;
  /** 可直接嵌入 markdown 的 URL */
  url: string;
  name: string;
  mime_type: string;
  byte_size: number;
};

/// 与后端 images::WIKI_IMAGE_MAX_BYTES 保持一致，超限直接前端拦截，
/// 免得 axum body-limit 抛出的英文解析错误透给用户。
export const WIKI_IMAGE_MAX_BYTES = 10 * 1024 * 1024;

export function uploadWikiImage(file: File) {
  if (file.size > WIKI_IMAGE_MAX_BYTES) {
    return Promise.reject(new Error(`「${file.name}」超过 10MB，无法上传`));
  }
  const form = new FormData();
  form.append('file', file);
  return apiUpload<WikiImageView>('/wiki/images', form, DOWNLOAD_TIMEOUT_MS);
}

// ---------- 文件附件 ----------

export type WikiFileView = {
  file_id: string;
  /** 可直接嵌入 markdown 链接的 URL */
  url: string;
  name: string;
  mime_type: string;
  byte_size: number;
};

/// 与后端 files::WIKI_FILE_MAX_BYTES 保持一致（tar.gz 等压缩包同样按此上限）。
export const WIKI_FILE_MAX_BYTES = 50 * 1024 * 1024;

export function uploadWikiFile(file: File) {
  if (file.size > WIKI_FILE_MAX_BYTES) {
    return Promise.reject(new Error(`「${file.name}」超过 50MB，无法上传`));
  }
  const form = new FormData();
  form.append('file', file);
  return apiUpload<WikiFileView>('/wiki/files', form, DOWNLOAD_TIMEOUT_MS);
}

export function deleteWiki(id: string) {
  return apiDelete<WikiView>(`/wikis/${id}`);
}

// ---------- 全文搜索 ----------

export type WikiSearchHit = {
  id: string;
  title: string;
  version: number;
  scope: WikiScope;
  scope_id: string | null;
  last_modified_at: string;
  /** 命中片段(标题或正文截取,含关键词上下文) */
  snippet: string;
};

export function searchWikis(keyword: string) {
  return apiGet<WikiSearchHit[]>(`/wikis/search?keyword=${encodeURIComponent(keyword)}`);
}

/** 导出 Markdown 源文本(附件下载,文件名由后端 Content-Disposition 给出) */
export function exportWiki(id: string) {
  return apiDownload(`/wikis/${id}/export`);
}

// ---------- 知识库首页聚合 ----------

/**
 * 首页单条文档(九个分组共用)。权限口径与搜索一致,后端已逐条过滤。
 *
 * `context` 按分组给一句人话上下文:
 * - granted → "祝遥 授权 · 可读写" / "祝遥 授权 · 目录《X》· 可阅读"
 * - my_tasks / review_tasks → "CSD-172 · 任务标题"
 * - managed_project → 项目名
 * - 其余分组为 null(前端按分组名自己解释)
 */
export type WikiHomeDoc = {
  wiki_id: string;
  title: string;
  scope: WikiScope;
  scope_id: string | null;
  created_at: string;
  last_modified_at: string;
  last_modified_by_name: string | null;
  context: string | null;
  /** 仅 granted 分组有值:授权时间(hero 候选池排序依据) */
  granted_at: string | null;
};

/**
 * 首页九分组一次取回(替代前端三趟 list + 内存排序)。
 * 每组最多 8 条,空组返回空数组 —— 前端「空组不渲染该节」。
 */
export type WikiHomePayload = {
  /** 最近授予我阅读的(文档级 + 目录继承代表),按授权时间倒序 */
  granted: WikiHomeDoc[];
  /** 别人写的、正文 @ 提到我 */
  mentioned: WikiHomeDoc[];
  /** 我负责的项目(名义 manager)里的文档 */
  managed_project: WikiHomeDoc[];
  /** 待我评审的任务所关联的文档 */
  review_tasks: WikiHomeDoc[];
  /** 我的进行中任务所关联的文档 */
  my_tasks: WikiHomeDoc[];
  /** 我创建的 */
  created: WikiHomeDoc[];
  /** 我改过(最后编辑是我、创建不是我) */
  edited: WikiHomeDoc[];
  /** 最近更新(全库可读范围) */
  recent: WikiHomeDoc[];
  /** 部门动态(我所在部门及祖先链的文档) */
  dept: WikiHomeDoc[];
};

export function getWikiHome() {
  return apiGet<WikiHomePayload>('/wikis/home');
}

// ---------- 版本管理 ----------

export function listVersions(wikiId: string, opts: { withContent?: boolean; page?: number; page_size?: number } = {}) {
  const params = new URLSearchParams();
  if (opts.withContent) params.set('with_content', 'true');
  if (opts.page) params.set('page', String(opts.page));
  if (opts.page_size) params.set('page_size', String(opts.page_size));
  const qs = params.toString();
  return apiGet<{ items: WikiVersionView[]; page: number; page_size: number; has_more: boolean; total: number }>(`/wikis/${wikiId}/versions${qs ? `?${qs}` : ''}`);
}

export function createBookmark(wikiId: string, commitMessage?: string) {
  return apiPost<WikiVersionView>(`/wikis/${wikiId}/versions`, { commit_message: commitMessage ?? null });
}

export function restoreVersion(wikiId: string, versionId: string) {
  return apiPost<RestoreResult>(`/wikis/${wikiId}/versions/${versionId}/restore`, {});
}

// ---------- 目录 (wiki_folders) ----------

export type WikiFolderView = {
  id: string;
  name: string;
  scope: WikiScope;
  scope_id: string | null;
  created_by: string;
  created_at: string;
  updated_at: string;
  /** 目录下文档数(后端计算,方便侧栏展示) */
  doc_count: number;
};

export type CreateWikiFolderInput = {
  name: string;
  scope: WikiScope;
  scope_id?: string;
};

/** 查某个 scope 下的目录列表 */
export function listWikiFolders(scope: WikiScope, scope_id?: string | null) {
  const q = new URLSearchParams({ scope });
  if (scope_id) q.set('scope_id', scope_id);
  return apiGet<WikiFolderView[]>(`/wiki/folders?${q}`);
}

export function createWikiFolder(input: CreateWikiFolderInput) {
  return apiPost<WikiFolderView>('/wiki/folders', input);
}

export function renameWikiFolder(folderId: string, name: string) {
  return apiPatch<WikiFolderView>(`/wiki/folders/${folderId}`, { name });
}

export function deleteWikiFolder(folderId: string) {
  return apiDelete<void>(`/wiki/folders/${folderId}`);
}

// ---------- 目录级授权 ----------

/**
 * 目录授权:目录下的文档**继承**它(「文档自己的授权优先,目录兜底」)。
 *
 * ⚠️ 项目目录与内置手册目录不支持(后端会拒),所以这两个场景不给入口。
 */
export type WikiFolderGrantView = {
  id: string;
  folder_id: string;
  grantee_type: 'user' | 'department';
  grantee_id: string;
  grantee_name: string;
  perm: 'read' | 'write';
  created_at: string;
};

export function listFolderGrants(folderId: string) {
  return apiGet<WikiFolderGrantView[]>(`/wiki/folders/${folderId}/grants`);
}

export function addFolderGrant(
  folderId: string,
  data: { grantee_type: 'user' | 'department'; account?: string; department_id?: string; perm: 'read' | 'write' },
) {
  return apiPost<WikiFolderGrantView>(`/wiki/folders/${folderId}/grants`, data);
}

export function revokeFolderGrant(folderId: string, grantId: string) {
  return apiPost<null>(`/wiki/folders/${folderId}/grants/${grantId}/revoke`, {});
}

// ---------- 公网公开的文档 ----------

/**
 * 公开文档页(**不要求登录**)。服务端只返回 `visibility === 'internet'` 的文档,
 * 且只含标题与正文 —— 没有 `scope` / `created_by` / `folder_id` 这类内部字段。
 *
 * `media_styles`:正文里图片/音视频的展示尺寸(只在 Y.Doc 里、不进 markdown,
 * 后端从 crdt_state 提取)—— 公开页靠它还原编辑器里用户拖出来的大小。
 */
export type PublicDoc = {
  id: string;
  title: string;
  content: string;
  media_styles?: {
    /** 图片 src → 缩放比例(显示宽 = 正文列宽 × ratio) */
    image_ratios?: Record<string, number>;
    /** 音/视频 URL → 像素宽度 */
    media_widths?: Record<string, number>;
  };
};

/** 拉一篇公开文档。没开公网 / 不存在 / 已删除一律 404(后端不区分,免得泄漏 id 是否存在)。 */
export function fetchPublicDoc(wikiId: string) {
  return apiGet<PublicDoc>(`/wiki/public/docs/${wikiId}`);
}
