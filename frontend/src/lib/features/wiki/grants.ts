/**
 * 授权行的**公共形状**:文档授权(`WikiGrantView`)与目录授权(`WikiFolderGrantView`)
 * 都满足它,所以 `GrantEditor.svelte` 能用一个组件渲染两者。
 *
 * 为什么不直接拿 `WikiGrantView` 当参数类型:目录授权没有 `wiki_id`;文档授权多一个
 * `source`。取交集 + 可选 `source` 就够了 —— 组件只关心「谁、什么权限、什么时候给的」。
 */
export type GrantRow = {
  id: string;
  grantee_type: 'user' | 'department';
  grantee_id: string;
  grantee_name: string;
  perm: 'read' | 'write';
  created_at: string;
  /**
   * 只有文档抽屉会传:
   * - `doc`(或缺省)  文档自己的授权,可以在这里收回;
   * - `folder`        从**所在目录**继承来的,只能去目录上改,所以不显示「收回」。
   */
  source?: 'doc' | 'folder';
};

/** 「添加授权」表单提交出来的载荷。**这就是发往后端的形状**，别往里加展示用字段。 */
export type GrantInput = {
  grantee_type: 'user' | 'department';
  account?: string;
  department_id?: string;
  perm: 'read' | 'write';
};

/**
 * 授权选择器选中的对象（**界面态**，不是请求体）。
 *
 * - 人用**登录账号**标识（后端 `addGrant` 只收 `account`）；
 * - 部门用**部门 id** 标识。
 *
 * `label` 只用于显示（触发框里的「已选：…」、新建目录弹窗里那条待提交记录）。
 * ⚠️ 别把 `label` 塞进 `GrantInput` —— 那会跟着请求一起发出去。
 */
export type GrantTarget =
  | { type: 'user'; account: string; label: string }
  | { type: 'department'; department_id: string; label: string };
