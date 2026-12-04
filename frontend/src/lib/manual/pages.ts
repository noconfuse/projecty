/// <reference types="vite/client" />
/**
 * 内置「产品使用手册」的页面清单 —— 供**构建期预渲染**产出对外静态页用。
 *
 * 正文唯一真源在仓库里，这里只负责「读进来 + 重写图片占位符」：
 *   · 任务页版使用手册 9 篇 → `docs/manual/*.md`
 *
 * ⚠️ `docs/manual/` 就是**直接编辑的真源**：2026-11-17 删掉了旧的写作源
 *      `deliverables/manual-v2/` 和 `scripts/sync_manual.py`。正文用
 *      `asset:<name>` 占位符（不再有 `assets/x.png` → `asset:x.png` 的转换步骤），
 *      图片放同目录 `docs/manual/assets/`，后端白名单在 `manual.rs::ASSETS`。
 *
 * ⚠️⚠️ 这份清单与后端 `backend/src/modules/wiki/manual.rs::PAGES` 是**同一批页面**：
 *      后端那份负责播种进知识库（登录用户 / Agent 读的那份），这份负责对外静态页
 *      （未登录访客 / 爬虫读的那份）。**改一处必须改另一处** —— 后端有一条 `cargo test`
 *      会直接读本文件比对，漂移会在测试里显形（见 `manual.rs` 的
 *      `frontend_manifest_matches_backend_pages`）。
 *
 * ⚠️ 图片：正文里写的是 `asset:<name>` 占位符，**后端播种时**才重写成
 *      `/api/v1/wiki/manual-assets/<name>`（见 `manual.rs::render_markdown`）。
 *      前端直接读 md，所以这里得自己做同一次重写 —— 同一规则两处实现，改一处要一起改。
 */
import system from '../../../../docs/manual/00-system.md?raw';
import org from '../../../../docs/manual/01-org.md?raw';
import project from '../../../../docs/manual/02-project.md?raw';
import tasks from '../../../../docs/manual/03-tasks.md?raw';
import daily from '../../../../docs/manual/04-daily.md?raw';
import wiki from '../../../../docs/manual/05-wiki.md?raw';
import agent from '../../../../docs/manual/06-agent.md?raw';
import governance from '../../../../docs/manual/07-governance.md?raw';
import desktop from '../../../../docs/manual/08-desktop.md?raw';

export type ManualPage = {
  /** URL 里的稳定段：`/manual/<slug>`（与后端 `manual.rs::PAGES` 的 slug 一一对应） */
  slug: string;
  /** 页内标题（不含「使用手册 · 」前缀） */
  title: string;
  markdown: string;
};

/** 图片占位符 `asset:foo.png` → 后端那条约定的公开路径。与 `manual.rs::render_markdown` 同口径。 */
function rewriteAssets(md: string): string {
  return md.replace(/asset:([A-Za-z0-9._-]+)/g, '/api/v1/wiki/manual-assets/$1');
}

export const MANUAL_PAGES: ManualPage[] = [
  { slug: 'system', title: '00 系统到手', markdown: rewriteAssets(system) },
  { slug: 'org', title: '01 组织与身份', markdown: rewriteAssets(org) },
  { slug: 'project', title: '02 立项目', markdown: rewriteAssets(project) },
  { slug: 'tasks', title: '03 拆活', markdown: rewriteAssets(tasks) },
  { slug: 'daily', title: '04 每天推进', markdown: rewriteAssets(daily) },
  { slug: 'wiki', title: '05 文档与知识', markdown: rewriteAssets(wiki) },
  { slug: 'agent', title: '06 让 Agent 开工', markdown: rewriteAssets(agent) },
  { slug: 'governance', title: '07 管住与追溯', markdown: rewriteAssets(governance) },
  { slug: 'desktop', title: '08 桌面助手', markdown: rewriteAssets(desktop) },
];

export const MANUAL_TITLE = '朴捷使用手册';

const FIRST_PAGE = MANUAL_PAGES[0];

/** 找一页；地址里带了不认识的 slug（或没带）就落回第一页 —— 别给访客一张空白页。 */
export function findManualPage(slug: string | null | undefined): ManualPage {
  return MANUAL_PAGES.find((p) => p.slug === slug) ?? FIRST_PAGE;
}

/** 从正文里抽一句做 meta description（跳过标题、图片、引用、表格、列表、图注）。 */
export function summarize(markdown: string): string {
  for (const raw of markdown.split('\n')) {
    const line = raw.trim();
    if (!line || /^[#!>|\-*]/.test(line)) continue;
    const text = line.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[*`_]/g, '').trim();
    if (text.length >= 12) return text.slice(0, 140);
  }
  return '朴捷内置产品使用手册：从系统到手、组织与项目，到拆活、每天推进、文档与知识、Agent 与桌面助手。';
}
