import { apiGet } from './client';

/**
 * 构建期能力开关（唯一真源 = 后端 GET /api/v1/capabilities）。
 *
 * 社区版构建不含 agent_egress 模块，enterprise=false；企业版构建为 true。
 * 前端据此决定企业功能显示真实数据还是「购买企业版」入口——
 * 不要在这里写死布尔值当开关：那等于把付费墙放在前端，改一下就绕过。
 * 判定逻辑在服务端且随构建固化，前端只读结论。
 *
 * 路径必须与后端 `modules/system/routes.rs` 注册的 `/capabilities` 一致：
 * 早期这里写成 `/system/capabilities`，后端没有这个前缀 ⇒ 恒 404 ⇒
 * 前端永远按「非企业版」渲染，企业版也只显示购买门（2026-12-21 修）。
 */
export interface Capabilities {
  enterprise: boolean;
  features: {
    agent_egress: boolean;
    key_risk_desk: boolean;
    run_trace: boolean;
    /** 审计风险规则（H1–H25 / A1–A15）判定：社区版恒 false，走购买门 */
    audit_risk: boolean;
  };
}

export function getCapabilities() {
  return apiGet<Capabilities>('/capabilities');
}
