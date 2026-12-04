/**
 * 「登录后去哪」的唯一判据：只接受**同源**的目标路径。
 *
 * ⚠️ 为什么不是「判 startsWith('//')」：最初就是字符串前缀判据，只挡 `//evil.com`
 *    这一种协议相对写法。但 http(s) 属于 URL 标准的 special scheme，反斜杠会被当成
 *    斜杠，于是 `/\evil.com` 不以 `//` 开头、却会被浏览器解析成 https://evil.com/ ——
 *    登录成功后把人甩去外站，是标准的钓鱼链路（假站照抄真登录页 → 登录"成功" → 跳仿冒站）。
 *    实测 `/\`、`/\\`、`/\/`、`/\\evil.com/path` 等 5 种写法全部能从前缀判据里逃出去。
 *    改成用浏览器自己的解析器解析、再比 origin，是**构造上**安全：以后再有新的绕过写法，
 *    只要它解析出来是外站就会被挡掉，不需要往字符串黑名单里补条目。
 *
 * 两个调用方：登录页（`?redirect=`）、助手免登录页（`?to=`）。
 */
export function safeRedirectTarget(raw: string | null | undefined, origin: string, fallback = '/dashboard'): string {
  if (!raw) return fallback;
  try {
    const target = new URL(raw, origin);
    if (target.origin !== origin) return fallback;
    return `${target.pathname}${target.search}${target.hash}`;
  } catch {
    return fallback;
  }
}
