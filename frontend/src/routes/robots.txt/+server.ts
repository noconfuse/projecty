/**
 * `GET /robots.txt` —— **构建期预渲染**成真正的静态文件。
 *
 * 之前线上 `/robots.txt` 返回的是 SPA 空壳 HTML + 200（后端把「找不到的路径」一律兜底成
 * `index.html`），对爬虫等于**根本没有 robots 文件**。这里补一个真的。
 *
 * `VITE_SITE_URL` 在构建期注入（对外站点的绝对地址）。没配就不写 `Sitemap:` 行 ——
 * 写一个相对路径的 sitemap 地址比不写更糟。
 */
export const prerender = true;

export function GET() {
  const site = (import.meta.env.VITE_SITE_URL ?? '').replace(/\/$/, '');
  const lines = ['User-agent: *', 'Allow: /', '', '# 接口不索引', 'Disallow: /api/'];
  if (site) lines.push('', `Sitemap: ${site}/sitemap.xml`);
  return new Response(lines.join('\n') + '\n', {
    headers: { 'content-type': 'text/plain; charset=utf-8' },
  });
}
