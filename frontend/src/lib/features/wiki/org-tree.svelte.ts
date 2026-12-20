import { getOrgTree } from '$lib/api/departments';
import type { DepartmentView, OrgTreeMember } from '$lib/api/types';

/**
 * 组织架构**全量**数据（所有部门 + 各自直属成员），供授权选择器使用。
 *
 * ⚠️ 数据源是 `GET /departments/org-tree`（**任何登录用户**都能调），
 *    **不是** `listDepartments()` —— 后者对非超管只返回「我所属的部门及其下级」，
 *    拿它做选择器会选不到别的部门的人。
 *
 * ⚠️ 做成**跨组件实例共享**的单例：三个调用处（文档权限抽屉 / 新建目录 / 目录权限）
 *    来回开关面板，不必各拉一遍。
 * ⚠️ 刻意**不设自动过期**：组织架构变动不频繁，要刷新就刷新页面。
 *    但**失败不置 `loaded`** —— 否则一次网络抖动会让选择器永久空着。
 */
class OrgTreeStore {
  departments = $state<DepartmentView[]>([]);
  members = $state<OrgTreeMember[]>([]);
  loading = $state(false);
  /** 非 `null` 表示上一次加载失败；界面据此给重试入口。 */
  error = $state<string | null>(null);
  /** 是否**成功**加载过。与 `loading` 分开：加载中也要能区分「首次」和「已有数据」。 */
  loaded = $state(false);

  /** 并发去重：多个组件同时 ensure 只发一个请求。 */
  #inflight: Promise<void> | null = null;

  /** 预分桶。⚠️ 别在渲染时对每个部门 `members.filter(...)` 一遍全量数组。 */
  byDept = $derived.by(() => {
    const map: Record<string, OrgTreeMember[]> = {};
    for (const member of this.members) {
      (map[member.department_id] ??= []).push(member);
    }
    return map;
  });

  membersOf(departmentId: string): OrgTreeMember[] {
    return this.byDept[departmentId] ?? [];
  }

  /** 首次调用真正发请求；已加载则直接返回；失败后可再次调用（=重试）。 */
  ensure(): Promise<void> {
    if (this.#inflight) return this.#inflight;
    if (this.loaded) return Promise.resolve();
    this.loading = true;
    this.error = null;
    this.#inflight = getOrgTree()
      .then((res) => {
        this.departments = res.data.departments;
        this.members = res.data.members;
        this.loaded = true;
      })
      .catch((error: unknown) => {
        this.error = error instanceof Error ? error.message : '加载组织架构失败';
      })
      .finally(() => {
        this.loading = false;
        this.#inflight = null;
      });
    return this.#inflight;
  }
}

export const orgTree = new OrgTreeStore();
