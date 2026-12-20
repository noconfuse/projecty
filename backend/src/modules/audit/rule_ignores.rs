//! 异常/风险**规则忽略**白名单（「忽略该规则」功能）。
//!
//! 为什么需要：A/H 系列规则全部内置（`anomalies.rs` / `risk.rs`），无法在界面调参，
//! 用户有些业务是「正常现象」却命中规则（如整点批量脚本触发 A5、定投机器人高频流转触发 A14）。
//! 允许按「规则 × 项目」（及全局）把某条规则静音，命中`（rule, project_id）`即不再产生
//! 异常事件 / 站内通知 / webhook（见 detect / alert_scanner 的过滤点）。
//!
//! 权限：项目级忽略 → 该项目 manager 或超管；全局忽略（project_id = NULL）→ 仅超管。
//! 原因：全局忽略会影响所有项目，项目经理只能管自己项目的规则噪音。

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use projecty_entity::{alert_rule_ignores, project_members, projects, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::Serialize;
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

use super::service::AuditError;

// ---------- 忽略集（预加载内存匹配） ----------

#[derive(Default)]
pub struct IgnoreSet {
    /// 全局忽略的规则（project_id = NULL）
    global: HashSet<String>,
    /// 项目级忽略：project_id -> rules
    per_project: HashMap<Uuid, HashSet<String>>,
}

impl IgnoreSet {
    /// 规则 `rule` 在 `project_id` 下是否被忽略。
    /// `project_id = None`（平台级事件）只响应全局忽略。
    pub fn is_ignored(&self, rule: &str, project_id: Option<Uuid>) -> bool {
        self.global.contains(rule) || project_id.and_then(|pid| self.per_project.get(&pid)).is_some_and(|s| s.contains(rule))
    }

    /// 测试专用：直接塞一条全局忽略（不走 DB）。
    #[cfg(test)]
    pub fn insert_global_for_test(&mut self, rule: &str) {
        self.global.insert(rule.to_owned());
    }
}

/// 全量加载忽略集（表很小，每次扫描/查询拉一次）。
pub async fn load_ignores(db: &DatabaseConnection) -> Result<IgnoreSet, sea_orm::DbErr> {
    let rows = alert_rule_ignores::Entity::find().all(db).await?;
    let mut set = IgnoreSet::default();
    for r in rows {
        match r.project_id {
            Some(pid) => {
                set.per_project.entry(pid).or_default().insert(r.rule.clone());
            }
            None => {
                set.global.insert(r.rule.clone());
            }
        }
    }
    Ok(set)
}

// ---------- CRUD（API 层，权限在 service 内校验） ----------

#[derive(Debug, Serialize)]
pub struct RuleIgnoreView {
    pub id: Uuid,
    pub rule: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub global: bool,
    pub reason: Option<String>,
    pub created_by: Uuid,
    pub created_by_name: String,
    pub created_at: chrono::DateTime<Utc>,
}

/// 校验规则编号格式：`A`/`H`/`E` + 1~2 位数字（A1/A3/H25/E1 …）。
/// 未知编号允许保存（规则表后续可能新增），只是永远匹配不到现网日志。
fn valid_rule(rule: &str) -> bool {
    if rule.len() < 2 || rule.len() > 3 {
        return false;
    }
    let bytes = rule.as_bytes();
    let head = (bytes[0] as char).to_ascii_uppercase();
    let tail = &rule[1..];
    (head == 'A' || head == 'H' || head == 'E') && tail.len() <= 2 && tail.bytes().all(|b| b.is_ascii_digit())
}

/// 当前用户是否可以管理某项目的忽略（项目 manager 或超管）。
async fn can_manage_project<C: ConnectionTrait + Send + Sync>(conn: &C, current_user: &CurrentUser, project_id: Uuid) -> Result<bool, sea_orm::DbErr> {
    Ok(project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::UserId.eq(current_user.user_id))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .one(conn)
        .await?
        .is_some())
}

pub async fn list_rule_ignores(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<Vec<RuleIgnoreView>, AuditError> {
    let rows = alert_rule_ignores::Entity::find().order_by_desc(alert_rule_ignores::Column::CreatedAt).all(db).await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }

    // 权限过滤：超管全量；项目经理只看「全局 + 自己管理的项目」。
    let visible_all = current_user.system_role.is_super_admin();
    let managed: HashSet<Uuid> = if visible_all {
        HashSet::new()
    } else {
        project_members::Entity::find()
            .filter(project_members::Column::UserId.eq(current_user.user_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| m.project_id)
            .collect()
    };

    // 显示名 / 项目名批量预取
    let creator_ids: Vec<Uuid> = rows.iter().map(|r| r.created_by).collect::<HashSet<_>>().into_iter().collect();
    let user_names: HashMap<Uuid, String> = users::Entity::find()
        .filter(users::Column::Id.is_in(creator_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|u| (u.id, if u.display_name.trim().is_empty() { u.account } else { u.display_name }))
        .collect();
    let project_ids: Vec<Uuid> = rows.iter().filter_map(|r| r.project_id).collect::<HashSet<_>>().into_iter().collect();
    let project_names: HashMap<Uuid, String> = if project_ids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(project_ids))
            .filter(projects::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect()
    };

    Ok(rows
        .into_iter()
        .filter(|r| {
            if visible_all {
                return true;
            }
            match r.project_id {
                Some(pid) => managed.contains(&pid),
                None => true, // 全局忽略对所有项目经理可见（虽不能删）
            }
        })
        .map(|r| RuleIgnoreView {
            id: r.id,
            rule: r.rule,
            project_id: r.project_id,
            // 项目可能已删除（list 时查不到）：给「未知项目」可读占位，避免前端裸 UUID。
            project_name: r.project_id.map(|pid| project_names.get(&pid).cloned().unwrap_or_else(|| "未知项目".to_owned())),
            global: r.project_id.is_none(),
            reason: r.reason,
            created_by: r.created_by,
            created_by_name: user_names.get(&r.created_by).cloned().unwrap_or_else(|| "已删除用户".to_owned()),
            created_at: r.created_at,
        })
        .collect())
}

pub async fn create_rule_ignore(db: &DatabaseConnection, current_user: &CurrentUser, rule: String, project_id: Option<Uuid>, reason: Option<String>) -> Result<RuleIgnoreView, AuditError> {
    let rule = rule.trim().to_ascii_uppercase();
    if !valid_rule(&rule) {
        return Err(AuditError::PreconditionFailed(format!("规则编号无效：{rule}")));
    }
    // 权限：超管可建任意级；项目经理只能建自己项目的，全局忽略仅超管。
    if current_user.system_role.is_super_admin() {
        // ok
    } else {
        match project_id {
            Some(pid) => {
                if !can_manage_project(db, current_user, pid).await? {
                    return Err(AuditError::Forbidden);
                }
            }
            None => return Err(AuditError::Forbidden), // 项目经理不得建全局忽略
        }
    }

    let mut queries = alert_rule_ignores::Entity::find().filter(alert_rule_ignores::Column::Rule.eq(&rule));
    let sm = queries.clone();
    if let Some(pid) = project_id {
        queries = sm.filter(alert_rule_ignores::Column::ProjectId.eq(pid));
    } else {
        queries = sm.filter(alert_rule_ignores::Column::ProjectId.is_null());
    }
    if queries.one(db).await?.is_some() {
        return Err(AuditError::PreconditionFailed(format!("规则 {rule} 已忽略")));
    }

    let now = Utc::now();
    let model_id = Uuid::now_v7();
    let reason_clone = reason.clone();
    let rule_clone = rule.clone();
    let model = alert_rule_ignores::ActiveModel {
        id: Set(model_id),
        rule: Set(rule.clone()),
        project_id: Set(project_id),
        reason: Set(reason),
        created_by: Set(current_user.user_id),
        created_at: Set(now),
    };
    model.insert(db).await?;

    // 审计留痕（audit:rule_ignore_created）
    let scope_label = project_id.map(|pid| format!("项目 {pid}")).unwrap_or_else(|| "全局".to_owned());
    crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "audit",
            action: "rule_ignore_created".to_owned(),
            project_id,
            task_id: None,
            target_type: "alert_rule_ignore".to_owned(),
            target_id: Some(model_id),
            summary: format!("忽略规则 {rule}（{scope_label}）"),
            diff: Some(serde_json::json!({ "rule": rule, "project_id": project_id, "reason": reason_clone })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;

    let project_name = match project_id {
        Some(pid) => projects::Entity::find_by_id(pid)
            .filter(projects::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .map(|p| p.name)
            .or_else(|| Some("未知项目".to_owned())),
        None => None,
    };
    let created_by_name = users::Entity::find_by_id(current_user.user_id)
        .one(db)
        .await?
        .map(|u| if u.display_name.trim().is_empty() { u.account } else { u.display_name })
        .unwrap_or_else(|| "未知用户".to_owned());

    Ok(RuleIgnoreView {
        id: model_id,
        rule: rule_clone,
        project_id,
        project_name,
        global: project_id.is_none(),
        reason: reason_clone,
        created_by: current_user.user_id,
        created_by_name,
        created_at: now,
    })
}

pub async fn delete_rule_ignore(db: &DatabaseConnection, current_user: &CurrentUser, ignore_id: Uuid) -> Result<(), AuditError> {
    let row = alert_rule_ignores::Entity::find_by_id(ignore_id).one(db).await?.ok_or(AuditError::NotFound)?;

    // 权限：超管全量；项目经理只能删自己项目的（全局忽略不可删）。
    if current_user.system_role.is_super_admin() {
        // ok
    } else if let Some(pid) = row.project_id {
        if !can_manage_project(db, current_user, pid).await? {
            return Err(AuditError::Forbidden);
        }
    } else {
        return Err(AuditError::Forbidden); // 全局忽略仅超管可删
    }

    let mut am: alert_rule_ignores::ActiveModel = row.clone().into();
    am.rule = Set(row.rule.clone());
    am.project_id = Set(row.project_id);
    am.reason = Set(row.reason.clone());
    am.created_by = Set(row.created_by);
    am.created_at = Set(row.created_at);
    am.delete(db).await?;

    let scope_label = row.project_id.map(|pid| format!("项目 {pid}")).unwrap_or_else(|| "全局".to_owned());
    crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "audit",
            action: "rule_ignore_deleted".to_owned(),
            project_id: row.project_id,
            task_id: None,
            target_type: "alert_rule_ignore".to_owned(),
            target_id: Some(ignore_id),
            summary: format!("取消忽略规则 {}（{scope_label}）", row.rule),
            diff: None,
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;

    Ok(())
}

// ---------- 后端过滤点（A 系列在 detect，H 系列在 scanner / enrich） ----------

/// 从异常事件列表中去掉被忽略规则的事件。
pub fn filter_events(events: &mut Vec<super::anomalies::AnomalyEvent>, ignores: &IgnoreSet) {
    events.retain(|e| !ignores.is_ignored(e.rule, e.project_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_rule_accepts_e_series() {
        assert!(valid_rule("E1"));
        assert!(valid_rule("E4"));
        assert!(valid_rule("A1"));
        assert!(valid_rule("H25"));
        assert!(!valid_rule("X1"));
        assert!(!valid_rule("E"));
    }
}
