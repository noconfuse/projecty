/**
 * 公开手册入口（`/manual`）—— 与落地页同一类页面：不套 AppShell、不要求登录，
 * 且**构建期预渲染**成带正文的静态 HTML。
 */
export const ssr = true;
export const prerender = true;
