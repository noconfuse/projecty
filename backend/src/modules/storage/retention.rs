//! 附件回收判据:一个文件「还有没有人要」。
//!
//! ⚠️ 判据**不是** `storage_files.ref_count`。
//! 那个计数器只在「上传时 +1」和「上传者手动删附件时 -1」两处动,
//! **没有任何代码在「文档正文里把附件删掉」时把它减掉** ——
//! 记账和事实会脱钩、只增不减,所以它不能用来决定删不删。
//!
//! 这里改成**现算引用集合**:每次回收前把下面四处扫一遍,出现在任一处就算「有人要」。
//!
//! ⚠️ 前两处是**外键表**,不是「逻辑引用」—— 判据必须覆盖**全部**指向 `storage_files` 的外键表
//! (目前就是这两张)。漏掉一张,删登记行时数据库就会用 `23503` 顶回来:
//! 外键是**物理**的,行只要还在(哪怕 `deleted_at` 非空)就挡着删除。
//!
//! | # | 引用来源 | 为什么这一处必须查 |
//! |---|---|---|
//! | 1 | 任务附件(**含软删行**) | `fk_task_attachments_file_id`。软删行仍在库里(可恢复、留痕),照样挡删除 |
//! | 2 | `wiki_file_refs` | `wiki_file_refs_file_id_fkey`,同理 |
//! | 3 | 文档**当前正文**(解码 CRDT 成 markdown) | 只查版本会漏掉「刚插入、还没被快照」的文件(快照每 300s 一次) |
//! | 4 | 文档**历史版本快照** | 历史随时可能恢复,所以历史里有就得留 |
//!
//! ⚠️ 第 3 条**必须解码成 markdown 再搜**,不能直接在 `crdt_state` 字节里搜 uuid ——
//! CRDT 会保留**删除墓碑**,搜字节会把「已经删掉的引用」也算成引用,于是永远清不掉。

use std::collections::HashSet;

use projecty_entity::{task_attachments, wiki_crdt, wiki_file_refs, wiki_versions};
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use super::service::StorageError;
use crate::modules::wiki::crdt;

/// 附件在正文里的两种 URL 前缀(见 `wiki/images.rs` / `wiki/files.rs` 的 `*_url()`)。
const FILE_URL_PREFIXES: [&str; 2] = ["/api/v1/wiki/images/", "/api/v1/wiki/files/"];

/// 扫描全部引用来源,返回「还有人要」的文件 id 集合。
///
/// 任何一步失败都返回 `Err`。调用方**必须**据此跳过本轮回收 ——
/// 引用集合不完整就意味着会把还要的文件当垃圾删掉,那比不清理糟得多。
pub async fn collect_referenced_file_ids(db: &DatabaseConnection) -> Result<HashSet<Uuid>, StorageError> {
    let mut referenced = HashSet::new();

    // 1) 任务附件:**不筛 deleted_at**。
    //    软删的行还在库里(可恢复、留痕),而 `fk_task_attachments_file_id` 是物理外键 ——
    //    只要行还在,删 `storage_files` 就会被数据库以 23503 顶回来。
    let rows = task_attachments::Entity::find().all(db).await?;
    for row in rows {
        referenced.insert(row.file_id);
    }

    // 2) `wiki_file_refs`:同样带外键(`wiki_file_refs_file_id_fkey`),同样不筛软删。
    let refs = wiki_file_refs::Entity::find().all(db).await?;
    for row in refs {
        referenced.insert(row.file_id);
    }

    // 3) 文档当前正文。**不筛 deleted_at**:软删文档可以恢复,它的引用同样要保住。
    let crdt_rows = wiki_crdt::Entity::find().all(db).await?;
    for row in crdt_rows {
        let doc = crdt::decode_state(&row.crdt_state).map_err(|error| StorageError::InvalidInput(format!("解码文档 {} 的 CRDT 失败:{error}", row.wiki_id)))?;
        extract_file_ids(&crdt::markdown_source(&doc), &mut referenced);
    }

    // 4) 历史版本快照:纯 markdown 文本,直接扫。
    let version_rows = wiki_versions::Entity::find().all(db).await?;
    for row in version_rows {
        extract_file_ids(&row.markdown_snapshot, &mut referenced);
    }

    Ok(referenced)
}

/// 从一段 markdown 里抽出附件 URL 中的文件 id。
///
/// 不用正则:URL 形状固定(`<前缀><36 字符 uuid>`),手写扫描更快也更可控。
fn extract_file_ids(text: &str, out: &mut HashSet<Uuid>) {
    for prefix in FILE_URL_PREFIXES {
        let mut from = 0usize;
        while let Some(offset) = text[from..].find(prefix) {
            let start = from + offset + prefix.len();
            if let Some(candidate) = text.get(start..start + 36)
                && let Ok(id) = Uuid::parse_str(candidate)
            {
                out.insert(id);
            }
            // 从 uuid 之后继续找,避免同一位置反复命中。
            from = start;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::extract_file_ids;
    use std::collections::HashSet;
    use uuid::Uuid;

    fn ids(text: &str) -> HashSet<Uuid> {
        let mut out = HashSet::new();
        extract_file_ids(text, &mut out);
        out
    }

    #[test]
    fn extracts_both_wiki_url_shapes() {
        let image = Uuid::now_v7();
        let file = Uuid::now_v7();
        let md = format!("![图](/api/v1/wiki/images/{image}/content)\n\n[报告](/api/v1/wiki/files/{file}/content)\n");
        let got = ids(&md);
        assert_eq!(got.len(), 2);
        assert!(got.contains(&image));
        assert!(got.contains(&file));
    }

    #[test]
    fn ignores_trailing_query_and_other_hosts() {
        let file = Uuid::now_v7();
        // 后面跟 `?x=1` 也要能抽出来(uuid 长度固定,不受后缀影响)。
        let got = ids(&format!("/api/v1/wiki/files/{file}/content?download=1"));
        assert!(got.contains(&file));
        // 别的路径不认。
        assert!(ids("/api/v1/attachments/01a0bd4d-a5d2-75c2-8490-4cd00d9cecd1/content").is_empty());
    }

    #[test]
    fn tolerates_truncated_and_garbage_input() {
        // 前缀在末尾、uuid 不完整、uuid 非法 —— 都不能 panic。
        assert!(ids("/api/v1/wiki/files/").is_empty());
        assert!(ids("/api/v1/wiki/files/short/content").is_empty());
        assert!(ids("/api/v1/wiki/files/zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz/content").is_empty());
        assert!(ids("").is_empty());
    }
}
