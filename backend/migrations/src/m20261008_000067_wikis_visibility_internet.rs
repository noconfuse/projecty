use sea_orm_migration::prelude::*;

/// `wikis.visibility` 增加第三档 `internet`(公网公开:**不登录**也能读)。
///
/// 三档之间是**包含关系**,不是三个独立开关:
///   - `private`  个人文档仅创建者 / 部门文档按部门结构
///   - `public`   登录用户全员可读
///   - `internet` 任何人可读,含没有账号的人
///
/// 所以只放宽 CHECK 约束、不新增列 —— 拆成两个布尔开关会造出
/// 「公网开了、登录用户反而不可读」这种说不通的组合,前端也没法用一个下拉表达。
///
/// ⚠️ 旧值语义**一个字都没改**:`public` 仍然是「登录用户全员」,不是公网。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE wikis DROP CONSTRAINT IF EXISTS ck_wikis_visibility").await?;
        db.execute_unprepared("ALTER TABLE wikis ADD CONSTRAINT ck_wikis_visibility CHECK (visibility IN ('private','public','internet'))")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        // 回滚前先把 internet 降回 private,否则旧约束(只认 private/public)加不回去
        db.execute_unprepared("UPDATE wikis SET visibility = 'private' WHERE visibility = 'internet'").await?;
        db.execute_unprepared("ALTER TABLE wikis DROP CONSTRAINT IF EXISTS ck_wikis_visibility").await?;
        db.execute_unprepared("ALTER TABLE wikis ADD CONSTRAINT ck_wikis_visibility CHECK (visibility IN ('private','public'))")
            .await?;
        Ok(())
    }
}
