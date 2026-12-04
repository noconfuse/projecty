/**
 * 两版 markdown 正文的**行级差异**。
 *
 * 为什么需要它：版本历史原先只列出版本号 / 类型 / 时间，用户看不出「这一版改了什么」，
 * 也就无从判断该回退到哪一版。差异必须在前端算 —— 后端只把每版正文发过来，
 * 这样「列表里的 +N/−M 摘要」和「弹窗里的逐行差异」用的是**同一份实现**，
 * 不会出现「摘要说改了 12 行、点开却对不上」。
 *
 * ⚠️ 正文用 `markdown_snapshot`，而**旧版本没有原文**（那一列 2026-09-20 才加、没回填），
 *    后端会降级成 AST 重建 —— 重建是**有损**的（丢行内格式 / 表格 / 图片），
 *    所以那种版本的差异会偏大。调用方要在界面上标明，别让用户以为是自己改的。
 *
 * 纯函数，无副作用，便于单测（本仓前端没有测试脚手架，
 * 见技能 `projecty-frontend-pure-logic-verification`）。
 */

export type DiffLine = {
  type: 'same' | 'add' | 'del';
  text: string;
};

/** 折叠掉的那一段：`{type:'skip'}` 不对应任何正文行。 */
export type SkipRow = { type: 'skip'; count: number };

export type DiffStats = {
  added: number;
  removed: number;
  unchanged: number;
};

/**
 * LCS 动态规划的单元格上限。
 * `O(n·m)` 的矩阵在「两版几乎无关」的长文档上会吃掉几十 MB —— 宁可退化成
 * 「整段删 + 整段加」（差异依然是对的，只是不够精细），也不能把页面卡死。
 * 40 万格 ≈ 630×630 行，普通文档（几十~几百行）远远够用。
 */
const MAX_CELLS = 400_000;

/** 按行切。统一换行符；**末尾的换行不算多出一行**（否则每次比较都白多一行空行）。 */
function splitLines(text: string): string[] {
  if (text === '') return [];
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  return lines;
}

/**
 * 行数（与 `splitLines` 同口径）。
 *
 * 除了自用，还给「逐行作者」做长度校验：后端存的作者数组长度必须与这一版正文的行数
 * 严格相等，否则整份标注都是错位的（见 `version-change-authors.ts`）。
 * 后端的 `modules/wiki/blame.rs::line_count` 是同一套切分规则，两边必须一致。
 */
export function lineCount(text: string): number {
  return splitLines(text).length;
}

/** 标准 LCS 回溯：相等取 same，否则往「剩余公共子序列更长」的一侧走。 */
function lcsDiff(a: string[], b: string[]): DiffLine[] {
  const n = a.length;
  const m = b.length;
  const dp: Uint32Array[] = [];
  for (let i = 0; i <= n; i++) dp.push(new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }

  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      out.push({ type: 'same', text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push({ type: 'del', text: a[i] });
      i++;
    } else {
      out.push({ type: 'add', text: b[j] });
      j++;
    }
  }
  while (i < n) out.push({ type: 'del', text: a[i++] });
  while (j < m) out.push({ type: 'add', text: b[j++] });
  return out;
}

/**
 * `before` → `after` 的行级差异。
 * 先掐掉公共前缀/后缀（改一处时能省掉绝大部分 DP），只对中间那段跑 LCS。
 */
export function diffLines(before: string, after: string): DiffLine[] {
  const a = splitLines(before);
  const b = splitLines(after);

  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;

  let tailA = a.length;
  let tailB = b.length;
  while (tailA > head && tailB > head && a[tailA - 1] === b[tailB - 1]) {
    tailA--;
    tailB--;
  }

  const out: DiffLine[] = [];
  for (let i = 0; i < head; i++) out.push({ type: 'same', text: a[i] });

  const midA = a.slice(head, tailA);
  const midB = b.slice(head, tailB);
  if (midA.length * midB.length > MAX_CELLS) {
    for (const text of midA) out.push({ type: 'del', text });
    for (const text of midB) out.push({ type: 'add', text });
  } else {
    for (const line of lcsDiff(midA, midB)) out.push(line);
  }

  for (let i = tailA; i < a.length; i++) out.push({ type: 'same', text: a[i] });
  return out;
}

export function diffStats(lines: DiffLine[]): DiffStats {
  let added = 0;
  let removed = 0;
  let unchanged = 0;
  for (const line of lines) {
    if (line.type === 'add') added++;
    else if (line.type === 'del') removed++;
    else unchanged++;
  }
  return { added, removed, unchanged };
}

/** 只改动了空白 / 换行的两版算「内容未变」，列表里就别显示 `+0 −0` 了。 */
export function hasChanges(stats: DiffStats): boolean {
  return stats.added > 0 || stats.removed > 0;
}

/**
 * 把连续未改动的行压成 `{type:'skip', count}`，只在每处改动上下各留 `context` 行。
 * 差异很小、文档很长时，这一步能把上千行压到十几行。
 *
 * ⚠️ **一行都没改时原样返回**。折叠的语义是「离改动太远的未改行不显示」，
 *    没有改动时这个条件无从谈起 —— 若照常折叠，整份文档会变成一个「… 省略 N 行」，
 *    调用方一旦漏判 `hasChanges` 就会给用户看一片空白。
 *
 * ⚠️ 保留下来的是**入参数组的同一批对象**（只做筛选，不重建）。这一点是刻意的：
 *    调用方可以先把额外信息（比如逐行作者）挂到行对象上，折叠后它还在。
 *    所以这里是泛型 —— 传 `AuthoredDiffLine[]` 进去，拿到的还是带作者的那些对象。
 */
export function collapseContext<T extends DiffLine>(lines: T[], context = 2): (T | SkipRow)[] {
  if (!lines.some((line) => line.type !== 'same')) return lines;

  const keep = new Array<boolean>(lines.length).fill(false);
  lines.forEach((line, index) => {
    if (line.type === 'same') return;
    const from = Math.max(0, index - context);
    const to = Math.min(lines.length - 1, index + context);
    for (let k = from; k <= to; k++) keep[k] = true;
  });

  const rows: (T | SkipRow)[] = [];
  let skipped = 0;
  for (let i = 0; i < lines.length; i++) {
    if (keep[i]) {
      if (skipped > 0) {
        rows.push({ type: 'skip', count: skipped });
        skipped = 0;
      }
      rows.push(lines[i]);
    } else {
      skipped++;
    }
  }
  if (skipped > 0) rows.push({ type: 'skip', count: skipped });
  return rows;
}
