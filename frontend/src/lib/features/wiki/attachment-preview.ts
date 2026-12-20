/**
 * wiki 文档里「附件链接」的预览判定。
 *
 * 编辑器插入附件时写的是**裸 markdown 链接** `[文件名](/api/v1/wiki/files/{id}/content)` ——
 * 链接里没有任何类型信息（站内附件 URL 是 UUID，看不出后缀），类型只能从**链接文字里的扩展名**推。
 * 所以这里只回答一个问题：给定 href + 链接文字，这是不是一个可预览的附件、属于哪一类。
 *
 * 两类命中：
 *   ① 站内附件 `/api/v1/wiki/files/{id}/content` —— **一律算附件**（用户上传时就是当附件插的，
 *      即使扩展名不认识也要给卡片，弹窗里退化成「下载」）；
 *   ② 站外链接 —— 只有**路径或链接文字带可预览扩展名**时才算。
 *      这条限制是必要的：否则正文里每个普通网页链接都会变成卡片。
 *
 * 纯函数，无副作用，便于单测（本仓前端没有测试脚手架，见 projecty-frontend-pure-logic-verification）。
 */

export type PreviewKind =
  | 'image'
  | 'pdf'
  | 'html'
  | 'docx'
  | 'xlsx'
  | 'csv'
  | 'audio'
  | 'video'
  | 'text'
  | 'markdown'
  | 'unsupported';

export type AttachmentLink = { url: string; name: string; kind: PreviewKind };

/** 扩展名 → 预览类型。不在表里的 = 不预览（站外链接则完全不认）。 */
const KIND_BY_EXT: Record<string, PreviewKind> = {
  pdf: 'pdf',
  docx: 'docx',
  xlsx: 'xlsx',
  html: 'html',
  htm: 'html',
  xhtml: 'html',
  md: 'markdown',
  markdown: 'markdown',
  mdown: 'markdown',
  png: 'image',
  jpg: 'image',
  jpeg: 'image',
  gif: 'image',
  webp: 'image',
  bmp: 'image',
  avif: 'image',
  svg: 'image',
  ico: 'image',
  // 音频 / 视频：**直连 src 播放**（不 fetch、不 blob）。
  // 实测 `Content-Disposition: attachment` 只约束导航类加载，不约束子资源 ⇒ 媒体元素不受影响，
  // 可以边下边播；走 fetch→blob 反而要把整个文件读进内存。
  mp3: 'audio',
  wav: 'audio',
  ogg: 'audio',
  oga: 'audio',
  m4a: 'audio',
  aac: 'audio',
  flac: 'audio',
  opus: 'audio',
  weba: 'audio',
  mp4: 'video',
  m4v: 'video',
  webm: 'video',
  ogv: 'video',
  mov: 'video',
  mkv: 'video',
  txt: 'text',
  log: 'text',
  csv: 'csv',
  tsv: 'csv',
  json: 'text',
  xml: 'text',
  yaml: 'text',
  yml: 'text',
  ini: 'text',
  conf: 'text',
  sql: 'text',
  sh: 'text',
  py: 'text',
  js: 'text',
  ts: 'text',
  css: 'text',
  rs: 'text',
  go: 'text',
  java: 'text',
  c: 'text',
  cpp: 'text',
  h: 'text'
};

/** 取扩展名（小写、不含点）；没有则空串。先剥掉 query/hash，再取最后一段的最后一个点之后。 */
export function extOf(value: string): string {
  const clean = value.split(/[?#]/)[0];
  const base = clean.slice(clean.lastIndexOf('/') + 1);
  const dot = base.lastIndexOf('.');
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : '';
}

/** 站内附件 URL：/api/v1/wiki/files/{id}/content。相对路径与绝对 URL 都认。 */
export function isWikiAttachmentHref(href: string): boolean {
  return /\/api\/v1\/wiki\/files\/[^/?#]+\/content(?:[?#]|$)/.test(href);
}

/**
 * 命中则返回附件信息；返回 null 表示**保持普通链接行为**（不套卡片、点击照旧）。
 *
 * @param href  链接地址（可以是 `/api/v1/...` 相对路径，也可以是 http(s) 绝对 URL）
 * @param label 链接文字 —— 站内附件的文件名只能从这里拿
 */
export function attachmentLinkOf(href: string, label: string): AttachmentLink | null {
  const text = label.trim();
  if (!href) return null;

  if (isWikiAttachmentHref(href)) {
    const name = text || '附件';
    // 站内附件认不出扩展名时归 unsupported：仍是卡片，只是弹窗里只给「下载」。
    return { url: href, name, kind: KIND_BY_EXT[extOf(name)] ?? KIND_BY_EXT[extOf(href)] ?? 'unsupported' };
  }

  // 站外：只认 http(s)，且路径或链接文字必须带可预览扩展名。
  if (!/^https?:\/\//i.test(href)) return null;
  let path = href;
  try {
    path = new URL(href).pathname;
  } catch {
    /* href 不是合法 URL 时退回原串做后缀判断 */
  }
  const kind = KIND_BY_EXT[extOf(path)] ?? KIND_BY_EXT[extOf(text)];
  if (!kind) return null;
  const fallback = decodeURIComponent(path.slice(path.lastIndexOf('/') + 1)) || '附件';
  return { url: href, name: text || fallback, kind };
}

/** 弹窗标题上那颗类型标签的文字。 */
export function kindLabel(kind: PreviewKind): string {
  switch (kind) {
    case 'image':
      return '图片';
    case 'pdf':
      return 'PDF';
    case 'html':
      return 'HTML';
    case 'docx':
      return 'Word';
    case 'xlsx':
      return 'Excel';
    case 'csv':
      return 'CSV';
    case 'audio':
      return '音频';
    case 'video':
      return '视频';
    case 'markdown':
      return 'Markdown';
    case 'text':
      return '文本';
    default:
      return '附件';
  }
}
