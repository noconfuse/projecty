/**
 * 落地页是**对外营销页**，必须能被搜索引擎读到 —— 所以它走**构建期预渲染**：
 * 产物是带正文的真 HTML，而不是纯 SPA 的空壳（爬虫不跑 JS，空壳等于没内容）。
 *
 * 根 `+layout.ts` 给全站设了 `ssr = false` / `prerender = false`（产品本体就是纯 SPA，
 * 这套必须保留）。这里按**路由粒度**覆盖回 `true`。
 *
 * 落地页的浏览器 API（滚动、动效、matchMedia）全在 `onMount` 里 ⇒ SSR 安全、可预渲染。
 */
export const ssr = true;
export const prerender = true;
