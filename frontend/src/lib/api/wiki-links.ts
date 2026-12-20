import { apiGet, apiPost } from './client';

/** 任务视角: 关联文档条目 (docs/15 一期) */
export type TaskWikiLinkView = {
  link_id: string;
  wiki_id: string;
  title: string;
  kind: string;
  version: number;
  last_modified_at: string;
  linked_by: string;
  linked_at: string;
  /** direct=本任务直接关联; inherited=沿父链继承 (解除需到 source_task_key 上操作) */
  source: 'direct' | 'inherited';
  /** 关联物理所在的任务 key; direct 时为本任务 */
  source_task_key: string;
};

/** 文档视角: 关联任务条目 */
export type WikiTaskLinkView = {
  link_id: string;
  task_id: string;
  task_key: string;
  title: string;
  status_name: string;
  status_category: string;
  linked_by: string;
  linked_at: string;
  /** manual=用户手动关联; handoff=交接单自动关联 */
  source?: 'manual' | 'handoff';
  /** handoff 时的轮次 */
  round_no?: number | null;
};

const key = (value: string) => encodeURIComponent(value);

export function listTaskWikiLinks(taskKey: string) {
  return apiGet<TaskWikiLinkView[]>(`/tasks/${key(taskKey)}/wiki-links`);
}

export function addTaskWikiLink(taskKey: string, wikiId: string) {
  return apiPost<TaskWikiLinkView>(`/tasks/${key(taskKey)}/wiki-links`, { wiki_id: wikiId });
}

export function removeTaskWikiLink(taskKey: string, wikiId: string) {
  return apiPost<{ message: string }>(`/tasks/${key(taskKey)}/wiki-links/${key(wikiId)}/delete`, {});
}

/**
 * 任务页「正文提到」的一行。
 *
 * ⚠️ 与「关联文档」是**两回事**：那边是显式挂上去的链接（`task_wiki_links`），
 * 这边只是**文档正文里写了这个任务编号**（`wiki_references` 里 `kind='task'` 的行）。
 * 后端会逐个文档做读权限校验，所以条数只含你看得见的文档。
 */
export interface DocMentionView {
  wiki_id: string;
  title: string;
  scope: string;
  scope_id: string | null;
  version: number;
  last_modified_at: string;
}

export function listTaskMentions(taskKey: string) {
  return apiGet<DocMentionView[]>(`/tasks/${key(taskKey)}/mentioned-in`);
}

export function listWikiTaskLinks(wikiId: string) {
  return apiGet<WikiTaskLinkView[]>(`/wikis/${key(wikiId)}/task-links`);
}
