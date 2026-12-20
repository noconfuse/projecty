/**
 * 「在表格单元格里粘贴一块表格」的处置判据 —— **唯一出口**。
 *
 * 背景（2026-10-09 实测）：
 * 光标落在表格单元格里时粘贴一块 Excel 表格，默认路径是
 * `@milkdown/plugin-clipboard` → `replaceSelection(表格 slice)`。
 * 表格 slice 在单元格里**放不下** ⇒ ProseMirror 会退到「最近的能容纳它的祖先」去插入
 * ⇒ **把原表劈成两半**，中间多插一张表（实测库里变成 3 张表）。数据没丢，但原表结构被毁。
 *
 * 本模块只负责**判断该怎么办**（纯函数，好测）；真正的文档改动在 `WikiEditor.svelte`
 * 里按这里给出的方案执行。
 *
 * ⚠️ 判据只有一处：想改「在表格里粘贴会怎样」，只改 `planTablePaste`，
 *   别在编辑器里再写一套 if。
 */

/** 一次粘贴的处置方案。 */
export type TablePastePlan =
  /** 不接管，交回默认粘贴路径（Milkdown 的富文本粘贴）。 */
  | { mode: 'pass' }
  /** 单个单元格 ⇒ 当普通文本插到光标处（符合「把这一格填上」的直觉）。 */
  | { mode: 'inline'; text: string }
  /** 一整块 ⇒ 并进当前表：插到当前行之后，不覆盖任何已有内容。 */
  | { mode: 'merge'; afterRowIndex: number; rows: string[][]; cols: number }

/** 一张表格的行列文本（行 × 单元格）。 */
export type TableRows = readonly (readonly string[])[];

/** 这张表最宽的一行有几格。空表返回 0。 */
export function tableCols(rows: TableRows): number {
  let max = 0;
  for (const row of rows) if (row.length > max) max = row.length;
  return max;
}

/**
 * 把每一行补齐 / 截断到 `cols` 格。
 *
 * GFM 表格**必须是矩形**（每行格数相同），所以并入前一定要先拉平。
 */
export function normalizeTableRows(rows: TableRows, cols: number): string[][] {
  return rows.map((row) => {
    const out: string[] = [];
    for (let i = 0; i < cols; i++) out.push(row[i] ?? '');
    return out;
  });
}

/**
 * 决定这次粘贴怎么处理。
 *
 * @param inCell          光标是不是在表格单元格里（不在就一律 `pass`，那是已验证正常的路）
 * @param currentRowIndex 当前单元格所在行在表里的下标（0 = 表头行）
 * @param currentCols     当前表有几列
 * @param pasted          从剪贴板 HTML 里抽出来的表格；粘的不是表格就传 `null`
 */
export function planTablePaste(input: {
  inCell: boolean;
  currentRowIndex: number;
  currentCols: number;
  pasted: TableRows | null;
}): TablePastePlan {
  const { inCell, currentRowIndex, currentCols, pasted } = input;

  // 不在表格里 —— 这条路径实测是好的（直接落成标准 markdown 表格），别接管。
  if (!inCell) return { mode: 'pass' };
  // 粘的不是表格（纯文本 / 段落）—— 单元格装得下，默认路径没问题。
  if (!pasted || pasted.length === 0) return { mode: 'pass' };

  // 只有一个单元格 ⇒ 用户是想「把这一格填上」，当文本插到光标处。
  if (pasted.length === 1 && pasted[0].length === 1) {
    return { mode: 'inline', text: pasted[0][0] ?? '' };
  }

  // 一块数据 ⇒ 并进当前表。
  // ⚠️ 列数取两者较大值：粘进来的更宽时，当前表会被撑宽（表头补空格），
  //    而不是把多出来的列**悄悄丢掉**。宁可多一格空的，也不能少数据。
  const cols = Math.max(currentCols, tableCols(pasted));
  return {
    mode: 'merge',
    afterRowIndex: currentRowIndex,
    rows: normalizeTableRows(pasted, cols),
    cols,
  };
}
