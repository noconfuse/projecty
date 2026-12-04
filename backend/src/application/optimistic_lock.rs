//! 乐观锁唯一出口（docs/21 第 4 层防线）。
//!
//! 语义：任何**修改**都必须基于请求方「宣称看到的版本」；版本已前进则拒绝（409）。
//! 锁字段统一用 `updated_at`（复用现有列，不新增 `version` 列，见 docs/21 D4）。
//!
//! 实现方式：在**写事务内** `SELECT … FOR UPDATE` 锁住目标行 —— 行锁保证「预检 → 写」
//! 之间别人改不动，再比对请求携带的 `expected_updated_at`。与「把每条 UPDATE 改造成
//! `WHERE updated_at = $2`」正确性等价，但改动面小一个数量级。
//!
//! 接入方式（第 2 步铺开到项目 / 里程碑 / 看板列时照抄）：
//! 1. 给实体 `Model` 实现 [`VersionedRow`]；
//! 2. 在写事务内、UPDATE **之前**调用 [`lock_and_check`]；
//! 3. 请求体加 `expected_updated_at: Option<DateTime<Utc>>`。

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DbErr, EntityTrait, QuerySelect, Select};

/// 带 `updated_at` 版本列的实体行。
pub trait VersionedRow {
    fn updated_at(&self) -> DateTime<Utc>;
}

impl VersionedRow for projecty_entity::tasks::Model {
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

impl VersionedRow for projecty_entity::projects::Model {
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

impl VersionedRow for projecty_entity::milestones::Model {
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

impl VersionedRow for projecty_entity::project_statuses::Model {
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

impl VersionedRow for projecty_entity::custom_field_definitions::Model {
    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

/// 乐观锁校验失败。
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// 请求未携带版本条件（docs/21 D5：不传即拒绝，无兼容分支）。
    #[error("缺少版本条件：请先读取最新数据，把 updated_at 原样作为 expected_updated_at 传回")]
    Missing,
    /// 版本已前进 —— 请求基于旧快照，拒绝覆盖。
    #[error("数据已被他人修改，请重新读取后重试")]
    Conflict,
    /// 目标行不存在（已被移除）。
    #[error("目标记录不存在")]
    NotFound,
    #[error(transparent)]
    Database(#[from] DbErr),
}

/// 在事务内锁定目标行并校验版本。
///
/// ⚠️ 必须在**写事务内**调用：`SELECT … FOR UPDATE` 的行锁只在事务结束前有效，
/// 事务外调用起不到「预检 → 写」的原子保护作用。
pub async fn lock_and_check<E, C>(conn: &C, select: Select<E>, expected: Option<DateTime<Utc>>) -> Result<(), LockError>
where
    C: ConnectionTrait + Send + Sync,
    E: EntityTrait,
    E::Model: VersionedRow,
{
    let row = select.lock_exclusive().one(conn).await?.ok_or(LockError::NotFound)?;
    let expected = expected.ok_or(LockError::Missing)?;
    if expected != row.updated_at() {
        return Err(LockError::Conflict);
    }
    Ok(())
}
