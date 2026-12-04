/**
 * 全项目唯一的「复制文本到剪贴板」出口。
 *
 * 为什么要统一：内网 http 环境 `navigator.clipboard` 不可用，得走 `execCommand`
 * 兜底。以前每个复制按钮各写一份兜底，有的漏了、有的超时时长不一致。这里收口，
 * 调用方只关心结果（boolean），把成功/失败怎么反馈交给按钮自己 —— 一律按钮态，
 * 不弹 toast（toast 会把注意力从正在做的事上拽走）。
 *
 * @returns 是否复制成功。失败时调用方应让按钮显示「复制失败」态，而不是静默。
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 权限被拒 / 非安全上下文 —— 走兜底
  }

  // execCommand 兜底：临时 textarea 选中后复制。this 必须挂在文档上才生效。
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.cssText = 'position:fixed;top:0;left:0;opacity:0;';
  document.body.appendChild(ta);
  ta.select();
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    /* 复制失败 */
  }
  ta.remove();
  return ok;
}
