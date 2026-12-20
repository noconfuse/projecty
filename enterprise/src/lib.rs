// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
//! 企业版能力开关。专有许可，见根目录 LICENSE-ENTERPRISE。
//!
//! 企业功能与社区版同仓维护，用 `#[cfg(feature = "enterprise")]` 隔离：
//! 社区版二进制不包含这些代码，也不提供运行时开关。
//! 本 crate 只暴露一个可供各模块查询的能力标记。

/// 企业版能力是否可用。社区版构建恒为 `false`；
/// `enterprise` feature 启用时返回 `true`。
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
