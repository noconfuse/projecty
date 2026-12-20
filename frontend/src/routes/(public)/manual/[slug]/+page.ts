import { MANUAL_PAGES } from '$lib/manual/pages';

/**
 * 公开手册的具体某一页（`/manual/<slug>`）—— 同样不要求登录、构建期预渲染。
 *
 * ⚠️ 地址里是 **slug**（`overview` / `quickstart` / …），不再是运行时生成的 UUID：
 *    预渲染要**在构建期枚举出所有地址**，而 UUID 只有跑起来才知道，枚举不了。
 */
export const ssr = true;
export const prerender = true;

/** 动态段不会自己展开 —— 把全部手册页交给预渲染器。 */
export function entries() {
  return MANUAL_PAGES.map((p) => ({ slug: p.slug }));
}
