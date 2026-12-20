/**
 * `@人` 内联自动补全浮层的状态。
 *
 * 由 `WikiEditor` 从「文档 + 光标」推导出来（`mentionQueryAt`）后上报给宿主，
 * 宿主据此渲染浮层、处理上下键 / Enter / Esc。
 *
 * ⚠️ 单独放一个模块，是为了让**编辑器与宿主共用同一个类型** —— 两边各写一遍必然会漂，
 *    而这里多一个少一个字段都不会报错（结构类型是宽进的）。
 */
export type MentionPopupState = {
  /** 那个 `@` 在文档里的位置 */
  from: number;
  /** 光标位置（= 查询词的结束处） */
  to: number;
  /** `@` 与光标之间的文本 —— 就是模糊搜索的查询词 */
  query: string;
  /** `@` 的**视口**坐标（来自 `EditorView.coordsAtPos`），浮层用 `position: fixed` 挂上去 */
  left: number;
  top: number;
  bottom: number;
};
