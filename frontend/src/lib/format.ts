// 统一格式化工具:字节数、日期、日期时间。

export const formatBytes = (bytes: number) => {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
};

export const formatDate = (value: string | number | Date) => new Date(value).toLocaleDateString('zh-CN');

export const formatDateTime = (value: string | number | Date) => new Date(value).toLocaleString('zh-CN');

/**
 * 相对时间（「3 小时前」）。
 * 一周以上回退成具体日期 —— 再往前「N 天前」就不如日期直观了。
 * ⚠️ 版本历史列表用它当主时间：版本号会跳（协同落库只 +1 版本号、不落版本行），
 *    光看「v51 / v47」用户会以为丢了版本，相对时间才符合直觉。
 */
export const formatRelativeTime = (value: string | number | Date, now: number = Date.now()) => {
  const ms = now - new Date(value).getTime();
  if (!Number.isFinite(ms)) return formatDate(value);
  if (ms < 0) return formatDate(value);
  const min = Math.floor(ms / 60000);
  if (min < 1) return '刚刚';
  if (min < 60) return `${min} 分钟前`;
  const hour = Math.floor(min / 60);
  if (hour < 24) return `${hour} 小时前`;
  const day = Math.floor(hour / 24);
  if (day < 7) return `${day} 天前`;
  return formatDate(value);
};

/** 行首类型徽标:扩展名前 4 位大写,无扩展名回退 FILE。 */
export const fileExt = (name: string) => {
  const extension = name.includes('.') ? (name.split('.').pop() ?? '') : '';
  return extension ? extension.slice(0, 4).toUpperCase() : 'FILE';
};
