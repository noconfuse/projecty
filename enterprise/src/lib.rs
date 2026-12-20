//! 企业版能力接缝（公开仓只放声明，不含实现）。
//!
//! 设计意图（见迁移清单第三节）：
//! - 社区版二进制里**不存在**企业功能代码，不是靠 `if (licensed)` 藏起来；
//! - 判定规则 E1–E4、风险聚合、Key 处置这些付费逻辑在私有实现里，
//!   构建企业版时由私有 crate 注入（私有内容永不入库）；
//! - 公开代码只依赖本文件定义的 trait / 开关，拿不到实现就降级。
//!
//! 本期（仓库整理阶段）这个文件只是占位接缝，先让 monorepo 编译跑通；
//! 真正的功能切分（把 agent_egress 等移到 trait 后面）在下一步做。

/// 企业版能力是否可用。公开构建恒为 `false`；
/// 企业版构建由私有实现覆盖为 `true`。
pub fn enterprise_available() -> bool {
    #[cfg(feature = "impl")]
    {
        crate::private::available()
    }
    #[cfg(not(feature = "impl"))]
    {
        false
    }
}

#[cfg(feature = "impl")]
mod private {
    pub fn available() -> bool {
        true
    }
}
