/// <reference types="vite/client" />
/**
 * 文档能力页（`/docs`）—— 与 `/landing` 同一类页面：不套 AppShell、不要求登录、
 * 构建期预渲染。2026-11-10 起定位为朴素「产品能力」下的功能详情页,
 * 回答「文档怎么参与一次交付」;不是第二个产品首页(无纸卡 hero / 主 slogan)。
 */
export const ssr = true;
export const prerender = true;
