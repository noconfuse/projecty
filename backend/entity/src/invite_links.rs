use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 邀请链接：登录成员生成，拿到链接的人在公开页自助注册，或登录后接受邀请加入部门。
/// token 是「拿到就能用」的分享凭证（明文存储，同网盘分享链接语义），
/// 有效性由 revoked_at / expires_at / max_uses 三者共同控制：
/// `use_count < max_uses` 才可用，默认 `max_uses = 1`（一次性）。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "invite_links")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(unique)]
    pub token: String,
    /// 创建者给链接起的备注（如「给市场部新人」），可空。
    pub label: Option<String>,
    /// 邀请加入哪个部门；NOT NULL，邀请链接必须绑定一个部门。
    #[sea_orm(column_type = "Uuid")]
    pub department_id: Uuid,
    pub created_by: Uuid,
    pub expires_at: DateTime<Utc>,
    /// 名额：最多被使用几次。默认 1，批量入职时显式开到 N。
    pub max_uses: i32,
    /// 已使用次数；达到 max_uses 即失效。
    pub use_count: i32,
    /// 名额用尽的时刻；一次性链接即被使用的时刻。
    pub consumed_at: Option<DateTime<Utc>>,
    /// 最后一个用掉名额的人。
    pub last_consumed_by: Option<Uuid>,
    /// 吊销时刻；非空即作废，已吊销不删除（保留审计痕迹）。
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
