// 审计内置规则目录（跨 A 系列时序异常 + H 系列静态风险）。
//
// 规则本身是硬编码的（anomalies.rs / risk.rs），不随数据变化；这里做一次到
// 前端的中文目录收口 —— 审计页「规则」tab 用它渲染所有内置规则，并可对每条
// 查看当前忽略状态（全局 / 项目级）后管理。
//
// 新增内置规则时：后端加规则 → 这里补一条 → 审计 tab 自动出现。

export type AuditRuleLevel = 'critical' | 'high' | 'medium' | 'low';

export type RuleCatalogItem = {
  rule: string; // 编号：A1 / H3 …
  name: string; // 中文名
  level: AuditRuleLevel; // 命中时的级别（H 系列可能按上下文升降级，这里给基准档）
  desc: string; // 触发说明
};

// —— A 系列：时序异常（docs/14 §3）。level 为该规则检测命中时的固定档。 ——
export const A_RULES: RuleCatalogItem[] = [
  { rule: 'A1', name: '状态震荡', level: 'high', desc: '同一任务 30 分钟内 ≥3 次状态流转且出现回跳（A→B→A）' },
  { rule: 'A2', name: '同字段反复修改', level: 'high', desc: '同一任务的同一个字段 10 分钟内被改 ≥3 次（疑似重试循环）' },
  { rule: 'A3', name: '重复创建', level: 'medium', desc: '10 分钟内创建多个标题高度相似的任务（疑似重试产生脏数据）' },
  { rule: 'A4', name: '批量滥用', level: 'high', desc: '单个 API Key 1 分钟内修改 ≥10 个不同任务（疑似脚本失控）' },
  { rule: 'A5', name: '高频调用', level: 'medium', desc: '单个 API Key 1 分钟内产生 ≥20 条操作日志（轮询/重试风暴前兆）' },
  { rule: 'A7', name: '人机冲突', level: 'high', desc: '5 分钟内人与 agent 交替修改同一字段且互相覆盖' },
  { rule: 'A8', name: '规则拒绝风暴', level: 'high', desc: '单个 API Key 10 分钟内被流转规则拒绝 ≥3 次（疑似死循环）' },
  { rule: 'A9', name: '顺序颠倒', level: 'medium', desc: '任务标记完成后 10 分钟内又补录工时或修改字段（先完成后补数据）' },
  { rule: 'A11', name: '文档编辑震荡', level: 'medium', desc: 'agent 10 分钟内对同一文档保存 ≥5 次（非 web 来源）' },
  { rule: 'A12', name: '删后重建', level: 'low', desc: '10 分钟内删除后又重建同名文档（疑似建错重来）' },
  { rule: 'A13', name: '急性拒绝突发', level: 'high', desc: '单个 API Key 1 分钟内被规则拒绝 ≥5 次（急性死循环信号）' },
  { rule: 'A14', name: '状态 churn', level: 'medium', desc: 'agent 10 分钟内对同一任务流转 ≥10 次（反复横跳/编排混乱）' },
  { rule: 'A15', name: '紧急切断绕过', level: 'critical', desc: 'Kill Switch（紧急切断）激活后仍有写操作成功落库' },
];

// —— H 系列：静态风险（docs/14 §2）。level 为命中时的基准档（部分规则按上下文升降级）。 ——
export const H_RULES: RuleCatalogItem[] = [
  { rule: 'H1', name: '删除 / 归档项目', level: 'critical', desc: '删除或归档整个项目，数据与历史受影响' },
  { rule: 'H3', name: '删除任务', level: 'high', desc: '删除任务；已完成或有工时记录时升级为 high' },
  { rule: 'H5', name: '删除评论', level: 'low', desc: '删除评论，影响沟通追溯' },
  { rule: 'H6', name: '回退已完成任务', level: 'high', desc: '已完成任务被回退，影响交付承诺与统计口径' },
  { rule: 'H7', name: '跨级跃迁', level: 'medium', desc: '跳过中间状态直接流转，可能绕过评审/验收' },
  { rule: 'H8', name: '修改负责人', level: 'medium', desc: '任务所有权转移，责任链变化' },
  { rule: 'H9', name: '修改评审人', level: 'low', desc: '影响验收环节' },
  { rule: 'H10', name: '修改截止 / 预估工时', level: 'medium', desc: '影响排期承诺与统计（进行中/已完成时升级）' },
  { rule: 'H11', name: '权限放大', level: 'high', desc: '成员被提升为 manager 或以 manager 身份加入' },
  { rule: 'H12', name: '移除项目成员', level: 'medium', desc: '名下任务可能成孤儿' },
  { rule: 'H13', name: '签发 / 吊销 API Key', level: 'medium', desc: '密钥生命周期操作，异常签发可能是盗号或私自发放' },
  { rule: 'H14', name: '变更流转规则', level: 'high', desc: '一次误配影响后续所有流转' },
  { rule: 'H15', name: '人工纠偏', level: 'medium', desc: '该操作被人工回退，说明出过问题' },
  { rule: 'H16', name: '删除文档', level: 'medium', desc: '知识资产丢失（有版本历史可恢复）' },
  { rule: 'H18', name: '版本回滚', level: 'medium', desc: '文档回滚到历史版本，内容出过问题' },
  { rule: 'H19', name: 'Webhook 变更', level: 'high', desc: '外推 URL 是数据外泄通道' },
  { rule: 'H20', name: '部门级授权变更', level: 'medium', desc: '授权影响面大于单成员' },
  { rule: 'H21', name: '用户治理操作', level: 'medium', desc: '创建或修改用户' },
  { rule: 'H22', name: '删除自定义字段', level: 'medium', desc: '级联删除全项目任务字段值' },
  { rule: 'H23', name: '更新业务字段值', level: 'low', desc: '任务自定义字段被修改，疑似篡改' },
  { rule: 'H24', name: '文档级授权变更', level: 'low', desc: '添加/修改/撤销文档授权' },
  { rule: 'H25', name: '数据导出', level: 'low', desc: '导出任务 / 文档 / 操作日志，外泄路径留痕' },
];

// —— E 系列：Agent 执行链路（docs/07 P2）。判的是有序步骤之间的因果，不是单条日志。 ——
export const E_RULES: RuleCatalogItem[] = [
  { rule: 'E1', name: '泄露链', level: 'critical', desc: '读敏感文件 → 命令编码/打包 → 出网，5 分钟内顺序发生' },
  { rule: 'E2', name: '换域名试探', level: 'high', desc: '单轮 ≥3 次出口拒绝且目标不同（疑似绕白名单）' },
  { rule: 'E3', name: '批量敏感读取', level: 'high', desc: '单轮读取 ≥3 个不同敏感文件' },
  { rule: 'E4', name: '凌晨异常活动', level: 'medium', desc: '00:00–05:00 起跑且有敏感读取或出网动作' },
];

export const RULE_CATALOG: RuleCatalogItem[] = [...A_RULES, ...H_RULES, ...E_RULES];

/** 按规则编号取目录项（未知编号返回 null）。 */
export function ruleOf(rule: string): RuleCatalogItem | null {
  return RULE_CATALOG.find((r) => r.rule === rule) ?? null;
}