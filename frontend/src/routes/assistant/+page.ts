/**
 * 产品介绍页，和 /landing 一样必须被搜索引擎读到 —— 构建期预渲染成真 HTML。
 * 根 +layout.ts 给全站设了 ssr = false，这里按路由粒度覆盖回来。
 */
export const ssr = true;
export const prerender = true;
