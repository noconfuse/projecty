import { MANUAL_PAGES } from '$lib/manual/pages';

/**
 * `GET /sitemap.xml` —— **构建期预渲染**成真正的静态文件。
 *
 * 之前线上 `/sitemap.xml` 返回的也是 SPA 空壳 HTML + 200（后端 `index.html` 兜底），
 * 对爬虫等于没有 sitemap。这里按 `$lib/manual/pages` 的清单把手册每一页都列进去。
 *
 * ⚠️ 只列**公开**页面：`/landing`（营销）、`/docs`（文档能力）、`/manual`（手册入口）、
 *    `/manual/<slug>`（每一页）。产品本体的页面（`/dashboard`、`/login`…）在登录门槛之后，不进 sitemap。
 */
export const prerender = true;

export function GET() {
  const site = (import.meta.env.VITE_SITE_URL ?? '').replace(/\/$/, '');
  const paths = ['/landing', '/docs', '/manual', ...MANUAL_PAGES.map((p) => `/manual/${p.slug}`)];
  const body = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...paths.map((p) => `  <url><loc>${site}${p}</loc></url>`),
    '</urlset>',
    '',
  ].join('\n');
  return new Response(body, {
    headers: { 'content-type': 'application/xml; charset=utf-8' },
  });
}
