//! m20261007_000064_wiki_line_authors: 给 wiki 加「逐行作者」两列。
//!
//! 背景：版本历史原先只能显示「一版一个创建人」，而那个创建人对自动快照是假的
//! （后台任务每 5 分钟自己跑，`created_by` 记的是任务随手挑的一个超管账号）。
//! 而一版里本来就可能有多人的修改 ⇒ 「这一行是谁写的」必须**在改动发生时**记下来，
//! 事后从纯文本快照里算不出来。
//!
//! 两列的分工：
//! - `wiki_crdt.line_authors`：**当前**正文的逐行作者，随每次协作落库一起写。
//! - `wiki_versions.line_authors`：快照那一刻把上面那份**抄一份**存进版本行，
//!   这样历史版本各自的逐行作者都留得住（只在最新那份上做不了 blame）。
//!
//! 格式（RLE，见 `backend/src/modules/wiki/blame.rs`）：
//! `{"v":1,"hash":<u64>,"runs":[{"u":"<uuid>|null","t":<unix 秒>|null,"n":<行数>}]}`
//! `u` 为 null 表示「未标注」（该行在上线之前就有、或对齐校验失败）。
//!
//! 两列都**可空**：存量数据一律 null，读取侧按「全部未标注」处理，不需要回填。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wiki_crdt ADD COLUMN line_authors JSONB;
ALTER TABLE wiki_versions ADD COLUMN line_authors JSONB;
"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wiki_crdt DROP COLUMN line_authors;
ALTER TABLE wiki_versions DROP COLUMN line_authors;
"#,
        )
        .await?;
        Ok(())
    }
}
