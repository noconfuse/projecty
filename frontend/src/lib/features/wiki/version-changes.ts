/**
 * 把版本列表配成「一版相对基准版」的差异。
 *
 * 为什么要单独一层：版本历史里真正难的不是算差异（那是 `text-diff.ts`），
 * 而是**决定哪一版跟哪一版比**。后端返回的列表有两个坑：
 *
 * 1. 只有**部分**版本留了档。`wikis.version` 每次协作落库都会 +1（`collab.rs` 攒够 50 次更新
 *    或 5 秒就写一次），但 `wiki_versions` 的行只在「5 分钟自动快照 / 手动书签 / 回滚」时才插。
 *    所以版本号是跳的（真实数据：「公开知识」18 行跨 v1…v51）。
 *    ⇒ 列表里**相邻两行**才是可比的「上一版」，不能拿 `version_number - 1` 去找。
 * 2. `markdown_snapshot` 那一列 2026-09-20 才加、**没有回填**，旧版本只能从 AST 重建，
 *    重建出来是**纯文本**（丢行内格式 / 表格 / 图片）。所以：
 *    - 两个重建版互比：两边一样素，差值仍然准；
 *    - 重建版跟有原文的版本比：格式差异会被算成改动 ⇒ 这种「混比」要标出来，
 *      否则用户会以为文档真被改了那么多。
 *    这个判据是 `mixedFidelity`，**不是**「有一侧是重建」。
 *
 * 纯函数、无副作用，便于单测（本仓前端没有测试脚手架，
 * 见技能 `projecty-frontend-pure-logic-verification`）。
 */

import { diffLines, diffStats, hasChanges, type DiffLine, type DiffStats } from './text-diff';

/** 参与比较所需的最小字段。`markdown` 缺省 = 列表没带正文。 */
export type DiffableVersion = {
  id: string;
  markdown?: string;
  /** 与后端 `VersionView.content_source` 同义。缺省按 `snapshot` 处理。 */
  content_source?: 'snapshot' | 'reconstructed' | 'empty';
  /**
   * 这一版正文的**逐行作者**原始 RLE。缺省 = 没记录（本功能上线前的版本）。
   * 解码 / 对位见 `version-change-authors.ts`。
   */
  line_authors?: unknown;
  /** `line_authors` 里出现的人名（后端解析好下发，前端拉不到用户列表）。 */
  author_names?: Record<string, string>;
};

export type VersionChange = {
  /** 基准版 id。`null` = 没有基准（列表里最旧的那一版）。 */
  baseId: string | null;
  /** 两侧正文都拿到了才算得出差异。列表没带 `with_content` 时是 `false`。 */
  comparable: boolean;
  /** 逐行差异。`comparable` 为 `false` 时是空数组。 */
  lines: DiffLine[];
  stats: DiffStats;
  /**
   * 两侧的**保真度不一样** —— 一边有原始 markdown，另一边是从 AST 重建的纯文本。
   * 此时重建那一侧缺的行内格式 / 表格 / 图片会被算成改动，差异偏大，界面要提示。
   *
   * ⚠️ 判据是「**不一样**」而不是「有一侧是重建的」：
   *    两侧都是重建时两边一样素，差值仍然是准的（真实 dev 库 115 组相邻对比里，
   *    48 组有重建、但只有其中一半是真的混比）。把「有重建」直接当有损会误报一大片。
   */
  mixedFidelity: boolean;
};

const NO_STATS: DiffStats = { added: 0, removed: 0, unchanged: 0 };

/** 重建出来的纯文本 —— 内容对，但**没有行内格式 / 表格 / 图片**。 */
const isReconstructed = (v: DiffableVersion) => v.content_source === 'reconstructed';

/** 有原始 markdown（`snapshot`，或没标来源时的默认）。 */
const isPlainSnapshot = (v: DiffableVersion) => v.content_source === undefined || v.content_source === 'snapshot';

/**
 * `target` 相对 `base` 的差异。
 *
 * `base` 传 `null` 表示「没有可比的上一个版本」—— 此时 `comparable = false`，
 * 界面应该什么都不显示，而**不是**显示「内容未变」（那会把「没得比」说成「没改」）。
 */
export function changeAgainst(base: DiffableVersion | null, target: DiffableVersion): VersionChange {
  // 混比 ⟺ 一边是**有原始 markdown**的版本、另一边是重建的纯文本。
  // ⚠️ `empty`（原文和 AST 都是空的）两边都不算：它本来就没有格式可丢，差值仍然准。
  //    漏掉这一条，「空版本 vs 之后有内容的版本」会被误报成差异偏大。
  const mixedFidelity =
    !!base &&
    ((isPlainSnapshot(base) && isReconstructed(target)) || (isReconstructed(base) && isPlainSnapshot(target)));
  if (!base || base.markdown === undefined || target.markdown === undefined) {
    return { baseId: base?.id ?? null, comparable: false, lines: [], stats: NO_STATS, mixedFidelity };
  }
  const lines = diffLines(base.markdown, target.markdown);
  return { baseId: base.id, comparable: true, lines, stats: diffStats(lines), mixedFidelity };
}

/**
 * 列表里每一版相对**它的上一版**的差异，返回值与 `versions` **下标对齐**。
 *
 * ⚠️ `versions` 必须是**最新在前** —— 后端 `list_versions` 就是这个顺序
 *    （`ORDER BY created_at DESC, version_number DESC`）。传反了差异就整片颠倒。
 */
export function changesAgainstPrevious(versions: DiffableVersion[]): VersionChange[] {
  return versions.map((v, i) => changeAgainst(versions[i + 1] ?? null, v));
}

/** 「与当前版本比」用的基准：把编辑器里的实时正文当成一个匿名版本。 */
export function currentVersion(markdown: string): DiffableVersion {
  return { id: '__current__', markdown, content_source: 'snapshot' };
}

/**
 * 版本列表里那一行右侧的摘要：`+3 −2` / `−7` / `内容未变`。
 *
 * ⚠️ **为 0 的那一侧不写出来** —— `+0 −7` 很容易被读成「没改」，
 *    而它其实是删了 7 行（真实数据里这种「单边」占相当一部分）。
 *
 * 返回 `null` = 这一行不该有摘要：没有基准版（列表最旧的那一版），
 * 或者没拿到正文（列表没带 `with_content`）。
 */
export function changeSummary(change: VersionChange): string | null {
  if (!change.comparable) return null;
  if (!hasChanges(change.stats)) return '内容未变';
  const parts: string[] = [];
  if (change.stats.added > 0) parts.push(`+${change.stats.added}`);
  if (change.stats.removed > 0) parts.push(`−${change.stats.removed}`);
  return parts.join(' ');
}
