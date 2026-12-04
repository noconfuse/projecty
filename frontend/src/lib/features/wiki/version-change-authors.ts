/**
 * 变更对比里的「这一行是谁写的」。
 *
 * 为什么单独一层：后端把每一版的**逐行作者**编码成一段 RLE 一起发过来
 * （`modules/wiki/blame.rs`，字段是 `WikiVersionView.line_authors`），
 * 而界面上要的是「差异行 → 作者」——两者之间的对位就是这里的事：
 *
 * 1. `same` 行同时存在于两侧，取**目标版**的归属（最新的那份；取不到退回基准版）；
 * 2. `add` 行只存在于目标版 ⇒ 取目标版；
 * 3. `del` 行只存在于基准版 ⇒ 取基准版。
 *
 * ⚠️ 对位靠的是**游标同步走**：差异行是「行级 diff」的结果，`same` 两侧都 +1，
 *    `add` 只 +1 目标侧，`del` 只 +1 基准侧。少走一步整份就错位一行。
 *
 * ⚠️ **老版本没有作者**：逐行作者是这次升级之后才开始记的（`wiki_versions.line_authors`
 *    是新加的一列、没有回填，也不可能回填 —— 快照存的是纯文本，文本里没有作者）。
 *    所以解码失败 / 长度对不上 / 整列全空 都必须退化成「没有作者」，
 *    **绝不能**拿一个对不上的数组硬套（错标比不标糟得多，与后端同一个口径）。
 *
 * 纯函数、无副作用，便于单测（本仓前端没有测试脚手架，
 * 见技能 `projecty-frontend-pure-logic-verification`）。
 */

import { lineCount, type DiffLine } from './text-diff';

/** 一行的作者。`user` 为 `null` = 未标注（该行早于本功能，或对齐校验没过）。 */
export type LineAuthor = {
  user: string | null;
  /** 这一行最后一次改动的 unix 秒。`user` 为 `null` 时无意义。 */
  at: number | null;
};

/** 与后端 `blame.rs::FORMAT_VERSION` 同一个值。改格式时后端会 +1，旧值在这里直接判不合法。 */
const FORMAT_VERSION = 1;

/** 单个 run 的行数上限，与后端 `blame.rs::MAX_RUN_LINES` 取同一个值（纯防御）。 */
const MAX_RUN_LINES = 200_000;

/**
 * 解码后端的逐行作者 RLE。
 *
 * `expectedLines` 是这一版正文的行数（`lineCount(markdown)`）—— 长度对不上就整份作废：
 * 后端在写的时候校验过一次，这里再校验一次，因为**错位的标注比没有标注更坏**
 * （界面上会指着一个无辜的人说「这行是他写的」）。
 *
 * 返回 `null` = 这一版没有可用的作者信息（老版本 / 格式不认识 / 长度对不上）。
 */
export function decodeLineAuthors(raw: unknown, expectedLines: number): LineAuthor[] | null {
  if (!raw || typeof raw !== 'object') return null;
  const v = raw as { v?: unknown; runs?: unknown };
  if (v.v !== FORMAT_VERSION) return null;
  if (!Array.isArray(v.runs)) return null;

  const out: LineAuthor[] = [];
  for (const run of v.runs) {
    if (!run || typeof run !== 'object') return null;
    const r = run as { u?: unknown; t?: unknown; n?: unknown };

    // `u` 只允许「字符串 uuid」或「null/缺省」；其它类型说明数据坏了，整份作废。
    let user: string | null;
    if (r.u === null || r.u === undefined) user = null;
    else if (typeof r.u === 'string') user = r.u;
    else return null;

    // 与后端一致：`t` 读不出来就当成「没有时间」，不算致命错误。
    const at = typeof r.t === 'number' ? r.t : null;

    const n = r.n;
    if (typeof n !== 'number' || !Number.isInteger(n) || n <= 0 || n > MAX_RUN_LINES) return null;
    for (let i = 0; i < n; i++) out.push({ user, at });
  }

  return out.length === expectedLines ? out : null;
}

/**
 * 把差异行逐条对到作者上，返回值与 `lines` **下标一一对应**。
 *
 * `base` / `target` 是两侧各自的逐行作者（`null` = 那一侧没有）。任一侧缺都不影响
 * 另一侧 —— 例如「与当前版本比」时基准是编辑器里的实时正文、本来就没有归属，
 * 但目标版（历史版本）的那几行依然能标出来。
 */
export function lineAuthorsForDiff(
  lines: DiffLine[],
  base: LineAuthor[] | null,
  target: LineAuthor[] | null,
): (LineAuthor | null)[] {
  let i = 0; // 基准版正文的行游标
  let j = 0; // 目标版正文的行游标
  const out: (LineAuthor | null)[] = [];
  for (const line of lines) {
    if (line.type === 'same') {
      // 两侧都有这一行。优先目标版（最新的归属）—— 一行可能被改走又改回来，
      // 那样目标版的归属才是准的；目标版没记（老版本）时退回基准版。
      out.push(target?.[j] ?? base?.[i] ?? null);
      i++;
      j++;
    } else if (line.type === 'del') {
      out.push(base?.[i] ?? null);
      i++;
    } else {
      out.push(target?.[j] ?? null);
      j++;
    }
  }
  return out;
}

/** 带作者的一行差异。`author` 为 `null` = 这一版没记到 / 这一侧没得记。 */
export type AuthoredDiffLine = DiffLine & { author: LineAuthor | null };

/**
 * 给差异行逐条挂上作者（返回新对象，不改入参）。
 *
 * 为什么要挂到**行对象**上、而不是另存一个平行的数组：`collapseContext` 会把连续未改动的
 * 行折叠掉，平行数组的下标就跟渲染行对不上了（踩过：折叠掉 3 行后，第 4 个渲染行取到了
 * 第 1 个差异行的作者）。挂到对象上则跟着对象走，折叠只筛不重建，天然不会错位。
 */
export function attachAuthors(lines: DiffLine[], authors: (LineAuthor | null)[]): AuthoredDiffLine[] {
  return lines.map((line, i) => ({ ...line, author: authors[i] ?? null }));
}

/** 这一版有没有任何一行能标出作者 —— 一行都没有就别在界面上留一列空「—」。 */
export function hasAnyAuthor(lines: { author: LineAuthor | null }[]): boolean {
  return lines.some((line) => !!line.author?.user);
}

/**
 * 作者显示名。后端已经把 `line_authors` 里出现过的 id 全解析成名字一起发过来了
 * （普通用户拉不到用户列表，前端换不出来），查不到只可能是数据被删了。
 */
export function authorName(author: LineAuthor | null, names: Record<string, string> | undefined): string {
  if (!author?.user) return '';
  return names?.[author.user] ?? '未知用户';
}

/** 作者改动时间 → `Date`（`at` 是 unix **秒**）。没有时间时返回 `null`。 */
export function authorTime(author: LineAuthor | null): Date | null {
  if (!author?.at) return null;
  return new Date(author.at * 1000);
}
