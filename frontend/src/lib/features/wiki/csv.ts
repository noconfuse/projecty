/**
 * CSV / TSV → 二维字符串数组。
 *
 * 为什么自己写而不引依赖：只需要 RFC 4180 的那个子集（引号包裹、`""` 转义、CRLF），
 * 约 40 行就够；引一个解析库反而多一个包要维护（本仓已有 `read-excel-file`，
 * 但它只读 xlsx，不认 csv —— 见 `node_modules/read-excel-file/browser/index.d.ts`）。
 *
 * ⚠️ 必须**限行限列**：附件上限 50MB，一个 50MB 的 CSV 可能有几十万行，
 *    整表塞进 DOM 会把页面卡死。超限就截断，由界面提示（`truncated`）。
 *
 * 纯函数、无副作用，便于单测（本仓前端没有测试脚手架，见 projecty-frontend-pure-logic-verification）。
 */

/** 表格最多渲染多少行 / 每行最多多少列。 */
export const CSV_MAX_ROWS = 2000;
export const CSV_MAX_COLS = 200;

export type CsvParse = {
  rows: string[][];
  /** 实际判定出的分隔符（界面可据此提示「按制表符解析」之类） */
  delimiter: string;
  /** 是否因超过行/列上限被截断 */
  truncated: boolean;
};

/** 候选分隔符，按「越专有越先试」的顺序 —— 逗号最后，因为它最容易被误判。 */
const CANDIDATES = ['\t', ';', '|', ','] as const;

/**
 * 猜分隔符：扩展名优先（`.tsv` 一定是制表符），否则数首行里哪个候选出现得最多。
 * 数不出来（单列文件）时退回逗号。
 */
export function sniffDelimiter(text: string, name = ''): string {
  if (/\.tsv$/i.test(name)) return '\t';
  const firstLine = text.split(/\r\n|\n|\r/, 1)[0] ?? '';
  let best: string = ',';
  let bestCount = 0;
  for (const d of CANDIDATES) {
    const n = firstLine.split(d).length - 1;
    if (n > bestCount) {
      bestCount = n;
      best = d;
    }
  }
  return best;
}

/**
 * 按 RFC 4180 解析。规则：
 *   · 字段可被 `"` 包裹；包裹内的分隔符与换行都是普通字符
 *   · 包裹内的 `""` 表示一个字面 `"`
 *   · `"` 只有出现在**字段开头**才起包裹作用（`ab"cd` 里的引号是字面量）
 *   · `\r\n` / `\n` / 裸 `\r` 都算换行
 *   · 开头的 BOM 去掉；结尾换行不产生空行
 *   · 引号没闭合也不死循环（按已读内容收尾）
 */
export function parseDelimited(
  text: string,
  delimiter: string,
  maxRows = CSV_MAX_ROWS,
  maxCols = CSV_MAX_COLS
): { rows: string[][]; truncated: boolean } {
  const src = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = '';
  let quoted = false;
  let truncated = false;
  let i = 0;

  const endField = () => {
    if (row.length < maxCols) row.push(field);
    else truncated = true;
    field = '';
  };
  const endRow = () => {
    endField();
    if (rows.length < maxRows) rows.push(row);
    else truncated = true;
    row = [];
  };

  while (i < src.length) {
    const ch = src[i];

    if (quoted) {
      if (ch === '"') {
        if (src[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        quoted = false;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"' && field === '') {
      quoted = true;
      i += 1;
      continue;
    }
    if (ch === delimiter) {
      endField();
      i += 1;
      continue;
    }
    if (ch === '\r') {
      endRow();
      i += src[i + 1] === '\n' ? 2 : 1;
      continue;
    }
    if (ch === '\n') {
      endRow();
      i += 1;
      continue;
    }
    field += ch;
    i += 1;
  }

  // 收尾：最后一行没有换行结尾时才补；否则末尾换行会多出一个空行
  if (field !== '' || row.length > 0) endRow();

  return { rows, truncated };
}

/** 一步到位：猜分隔符 → 解析。 */
export function parseCsv(text: string, name = ''): CsvParse {
  const delimiter = sniffDelimiter(text, name);
  const { rows, truncated } = parseDelimited(text, delimiter);
  return { rows, delimiter, truncated };
}
