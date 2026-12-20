use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 项目绑定的代码仓库元数据：一个项目一条，只存「代码在哪」的地址。
///
/// 刻意不存默认分支 / 工作区路径：前者 webhook payload 自带 `ref`、agentd push 推当前
/// 分支上游，无人读且会与远端漂移；后者是员工本机绝对路径、每人不同。详见
/// docs/plans/20261122-代码共享采用外挂式关联.md。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "project_repos")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub project_id: Uuid,
    pub remote_url: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
