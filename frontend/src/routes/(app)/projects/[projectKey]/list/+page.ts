import { redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

// 列表已并入「任务」tab 的视图切换:旧链接 307 到新路由并固定列表视图,保留 period_id 等查询参数。
export const load: PageLoad = ({ params, url }) => {
  const search = new URLSearchParams(url.searchParams);
  search.set('view', 'list');
  redirect(307, `/projects/${encodeURIComponent(params.projectKey)}/tasks?${search.toString()}`);
};
