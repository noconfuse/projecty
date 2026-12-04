import { apiGet, apiPost, apiPatch, apiDelete } from './client';

/**
 * 全局**文档模板**（docs/20 §7）。
 *
 * ⚠️ 别和 `$lib/api/templates.ts` 搞混：那个是**项目模板**（`/project-templates`，
 * 一键建项目 + 建周期用），两套东西重名不重义 —— 所以本文件叫 `doc-templates.ts`。
 *
 * 模板是**全局共享**的（用户 2026-10-09 拍板）：`doc_templates` 表里**没有**
 * `project_id` / `department_id`，任何人（只要登录）都能看到、都能用。
 * 这不是一条权限配置，是**表结构本身**决定的 —— 别为了「给某个部门单独一套模板」
 * 往表里加维度，那会把「全局」这个性质变成要维护的规则。
 */
export type DocTemplateView = {
  id: string;
  title: string;
  description: string | null;
  /**
   * 分类维度（产品资产）：内置模板按用途归类（会议/汇报/复盘/流程/需求/交接），
   * 用户自建恒为「通用」，接口不开放写。选择器按它分组展示。
   */
  category: string;
  /** 模板正文（markdown）。套用 = 整段替换文档正文。 */
  source: string;
  /**
   * 随二进制播种的内置模板（会议纪要 / 周报 / 项目复盘 / SOP / PRD）。
   * 界面上标一个「内置」角标 —— 它只读，用户删不掉也改不了。
   */
  is_builtin: boolean;
  created_by: string | null;
  /** 创建者显示名，后端解析（普通用户拉不到用户列表）。内置模板为 null。 */
  created_by_name: string | null;
  /**
   * 服务端算好的「我能不能改这个模板」。**前端别自己推**：
   * 判据只有后端 `doc_templates::service::can_edit` 一处
   * （超管什么都能改；内置模板对其余人只读；其余模板仅创建者本人可改）。
   */
  can_edit: boolean;
  created_at: string;
  updated_at: string;
};

/** 全部模板（后端已按「内置在前、再按标题」排好，前端别再排一遍）。 */
export function listDocTemplates() {
  return apiGet<DocTemplateView[]>('/doc-templates');
}

export function createDocTemplate(data: { title: string; description?: string; source?: string }) {
  return apiPost<DocTemplateView>('/doc-templates', data);
}

/** 只传要改的字段。同名冲突后端回 409（「同名模板已存在」）。 */
export function updateDocTemplate(
  id: string,
  data: { title?: string; description?: string; source?: string },
) {
  return apiPatch<DocTemplateView>(`/doc-templates/${id}`, data);
}

export function deleteDocTemplate(id: string) {
  return apiDelete<DocTemplateView>(`/doc-templates/${id}`);
}
