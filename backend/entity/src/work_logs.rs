use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 人工登记的工时：数由人说，日期由人定。
pub const SOURCE_MANUAL: &str = "manual";
/// 任务进完成列时按预估工时自动补的那条：数来自计划，不是事实。
pub const SOURCE_AUTO: &str = "auto";

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "work_logs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub project_id: Uuid,
    pub task_id: Option<Uuid>,
    pub user_id: Uuid,
    pub work_date: NaiveDate,
    pub hours: Decimal,
    /// 来源：`manual` = 人报的数，`auto` = 完成任务时按预估工时补的。
    /// 两者口径不同，求和时要能分开（见迁移 m20261114_000093）。
    pub source: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
    pub delete_reason: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
