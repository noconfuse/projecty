import { redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

// 子任务场景由「任务」tab 列表视图(↳ 缩进 + 父任务筛选)承接:旧链接 307 到新路由并固定列表视图。
export const load: PageLoad = ({ params, url }) => {
  const search = new URLSearchParams(url.searchParams);
  search.set('view', 'list');
  redirect(307, `/projects/${encodeURIComponent(params.projectKey)}/tasks?${search.toString()}`);
};
