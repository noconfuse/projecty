use sea_orm_migration::prelude::*;

/// 邀请链接**必须**指定部门：
/// - 开发阶段不考虑旧链接，department_id 设为 NOT NULL；
/// - 创建邀请接口要求必须传 department_id，后端再校验邀请人是否有权邀请到该部门；
/// - CASCADE 删除：部门被删时，指向它的邀请链接一并失效（数据一致性）。
///
/// ⚠️ **本迁移曾漏注册**（`migrations/src/lib.rs` 的 `mod` 列表与 `migrations()` vec 两处都没写），
/// 后果是 `invite_links` 永远拿不到 `department_id` 列，而 entity 与服务层已经按 NOT NULL 读它
/// ⇒ `GET /api/v1/invites` 直接 **500**（线上实测），部门详情页的邀请链接整块用不了。
///
/// ⚠️ 语句顺序是刻意的，别改回「一条 ADD COLUMN ... NOT NULL」：
/// 库里已经有旧邀请链接时，直接加 NOT NULL 列会报 `column "department_id" contains null values`，
/// 迁移失败且**已经改掉的部分不会回滚**，表现是「迁移没跑成，接口一直 500」——
/// 和漏注册的症状一模一样，很容易误判成没修好。
/// 这里的写法还顺带做到**可重复执行**（`IF NOT EXISTS` + 只删仍为 NULL 的行）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        // 1) 先加**可空**列（含 FK + CASCADE）。
        db.execute_unprepared(
            r#"ALTER TABLE invite_links
                ADD COLUMN IF NOT EXISTS department_id uuid
                REFERENCES departments(id) ON DELETE CASCADE"#,
        )
        .await?;

        // 2) 本功能上线前建的邀请链接没有部门归属，无法推断；新版注册流程必须按部门自动入组，
        //    这些链接在业务上已经用不了 ⇒ 作废。**这一步不能省**，否则第 3 步必然失败。
        //    ⚠️ 只删仍为 NULL 的行：迁移重跑时，新链接（有部门）不会被误删。
        db.execute_unprepared("DELETE FROM invite_links WHERE department_id IS NULL").await?;

        // 3) 再收紧成 NOT NULL。
        db.execute_unprepared("ALTER TABLE invite_links ALTER COLUMN department_id SET NOT NULL").await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE invite_links DROP COLUMN IF EXISTS department_id").await?;
        Ok(())
    }
}
