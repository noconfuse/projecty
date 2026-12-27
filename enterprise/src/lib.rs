// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! 企业版能力接缝。社区版恒 `false`；`impl` feature 启用时引入公开仓之外的私有实现。
//! 私有实现路径见 `LICENSE` 第 2 节；本文件不含任何企业判定逻辑。

/// 企业版能力是否可用。社区版构建恒为 `false`。
pub fn enterprise_available() -> bool {
    #[cfg(feature = "impl")]
    {
        mod private {
            pub fn available() -> bool {
                include!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../private-enterprise/enterprise/src/impl.rs"
                ))
            }
        }
        private::available()
    }
    #[cfg(not(feature = "impl"))]
    {
        false
    }
}
