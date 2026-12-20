//! Agent 通道：给**本地运行器**（`agentd`）拉「该我处理的事件」。
//!
//! ## 为什么复用 `notifications` 而不是新建事件表
//!
//! 通知表本来就具备运行器需要的一切：按接收人、uuid v7 主键（时间有序）、
//! 任务/项目 key 快照、文案、时间戳。而 `notify()` / `notify_alert()` 是**唯一**的
//! 通知产生入口（业务侧所有调用点全部经过它）⇒ **一处复用即覆盖全部业务事件**，
//! 不用在每个业务动作里再补一次「发事件」。
//!
//! ## 防环**不在这一层**
//!
//! `notifications::service::notify()` 本来就有「**自己引起的变更不给自己发通知**」
//! （`if *user_id == actor.user_id { continue }`）—— 那是**账户维度**的通用逻辑，
//! 覆盖全部业务动作。所以这里**不需要、也不该**再判一次「这条是不是 agent 造成的」：
//! 判了反而会误杀「**别人的 agent 给我派活**」这个主场景 —— 那条通知的发起者
//! 正是**另一个 agent**，按「发起者是 agent 就跳过」的逻辑会被直接丢掉。
//!
//! ## 两条过滤
//!
//! 1. `user_id = 当前身份` —— 只能拉自己的。API Key 就是用户身份的完整克隆（docs/17 §2.1），
//!    所以「哪把 Key 拉」天然决定「拉谁的事件」。
//! 2. **「轮到我了」的白名单**（见 `actionable_notification`）—— 只放 6 个 kind：
//!    - `type = 'mentioned'` ⇒ 有人**点名找我**：任务里 @我、文档里 @我。**无条件可执行。**
//!      后者（`wiki_id` 非空）事件名由 `notification_event_type` 派生成 `doc.mentioned`。
//!      ⚠️ **只放 `mentioned`**：`doc_changed`（文档被改）是「通知你一声」，不该拉 agent。
//!    - `type = 'annotated'` ⇒ 文档里**我写的行被批注** = 点名叫我来改，与 @提及 同级，
//!      事件名派生成 `doc.annotated`。只放「创建批注」（`recipient_role` 为空）；
//!      「批注被解决 → 回告批注作者」（role = reporter）是「通知你一声」，不进。
//!    - `assigned` / `review_requested` / `status_changed` / `unblocked` ⇒ 明确「轮到我」的任务类。
//!      这几个里**「我仅仅是创建人」的不进**（`recipient_role = 'reporter'`）：创建人收到的
//!      多是「通知你一声」（别人把任务推进了），不该拉起运行器。
//!
//!    ⚠️⚠️ **必须是白名单，不能写成「`wiki_id IS NULL` 就放行」那种宽口径。**
//!    运行器侧**没有任何事件名过滤**（收到什么就做什么，见 `agentd::runner::dispatch`），
//!    所以这里的放行集合**就是**「agent 会被拉起来的所有情形」。宽口径会把
//!    `commented`（评论没 @我）/ `risk_alert`（告警只给人看）/ `deleted` / `created`
//!    这些「通知一声」的事件一起放进去，白拉起 agent 白跑一趟。
//!
//!    「该不该动手」这层**下沉到后端内置**，运行器里既不配角色、也不配事件 —— agent 就是
//!    这把 API Key 的身份映射，只该拿到「轮到我了」的事件。
//!
//! ## 为什么事件里还带「角色」
//!
//! 通知的收件人常是「创建人 + 负责人 + 评审人」三合一，同一条 `task.status_changed`
//! 对创建人是「通知你一声」、对负责人才是「轮到你了」。`recipient_role`
//! （`assignee` / `reviewer` / `reporter` / `other`，值在 `notify()` 落库时就算好）
//! 就是用来在**这一层**把创建人筛掉的（projecty-agent/docs/23 §7.6）—— 运行器侧不再自己过滤。
//! 该列同时供审计 / 展示 / 模板变量 `{{recipient_role}}` 使用。
//!
//! ## 游标语义
//!
//! - **不传 `since`**：把游标对齐到「当前最新一条」，**不回放历史** ——
//!   否则运行器第一次启动会把历史上所有分派事件一次性拉出来，瞬间拉起一堆 agent。
//!   ⚠️ **并且一定会回一个非空游标**：该用户还没有任何任务类通知时，现造一个「此刻」的
//!   uuid v7 顶上。少了这一条就会出事：客户端手里始终是空的 ⇒ 下次请求仍然「不传 `since`」
//!   ⇒ 服务端**又对齐一次** ⇒ 两次请求之间产生的那条事件被静默跳过，而且回给它的游标
//!   正好指向它、永远不回头拿。丢的恰好是「有人给你派活」—— 整条链路的触发点。
//! - **传 `since`**：返回它之后的事件。游标就是上一条事件的 `id`。
//! - ⚠️ 游标比较用 **`(created_at, id)` 复合**，不能只比 `id`：uuid v7 的字节序在
//!   **同一毫秒内不保证单调**（非时间位是随机的），只比 id 会漏掉同毫秒内产生的通知，
//!   而漏掉 = 一个 agent 静默没被触发。
//!   游标那条记录不在表里时（目前只可能是上面现造的「此刻」游标 —— 没有任何代码删通知、
//!   表上也没有外键级联）同样不能只比 id，要退化成按**游标内嵌的毫秒时间戳**比 `created_at`。

use chrono::{DateTime, Utc};
use projecty_entity::{notifications, operation_logs};
use sea_orm::{ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::config as projecty_config;
use crate::http::extractors::CurrentUser;
use crate::modules::audit::service as audit_service;
use crate::modules::audit::service::OperationLogView;
use crate::modules::notifications::service as notifications_service;
use crate::modules::tasks::service as tasks_service;
use crate::application::authz;

/// 长轮询默认等待秒数。
const DEFAULT_WAIT_SECS: u64 = 25;
/// 长轮询上限。留出余量，避免撞上反向代理的读超时。
const MAX_WAIT_SECS: u64 = 55;
/// 两次查询之间的间隔。
const POLL_STEP_MS: u64 = 1000;
/// 单次最多返回多少条 —— 防止运行器被一次性刷屏（也是「事件雪崩」的第一道闸）。
const MAX_EVENTS: u64 = 50;

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    /// 上次拿到的最后一个事件 id。**不传 = 从「现在」开始**，不回放历史。
    pub since: Option<Uuid>,
    /// 没有新事件时最多挂多久（秒）。默认 25，上限 55。
    pub wait: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct AgentEvent {
    /// 事件唯一 id（= 通知 id）。运行器按它去重，重投不会重复开工。
    pub id: Uuid,
    /// 站内通知的原始 `type`（`assigned` / `review_requested` / `risk_alert` …）。
    pub kind: String,
    /// **对外事件名**（`task.assigned` / `alert.raised` …），与 `webhook_subscriptions.events`
    /// 同一套词表（走 `notifications::service::notification_kind_to_event`）。
    /// 运行器的规则就按它匹配；无映射时为 `null`。
    pub event_type: Option<String>,
    /// **收件人在这条任务里的角色**：`assignee` / `reviewer` / `reporter` / `other`。
    /// 运行器可据此区分「轮到我了」与「只是通知我」；告警类无任务角色时为 `null`。
    pub recipient_role: Option<String>,
    pub project_key: Option<String>,
    pub task_key: Option<String>,
    /// 文档类事件（`doc.mentioned`）的深链目标；任务 / 告警类为 `null`。
    pub wiki_id: Option<Uuid>,
    pub actor_name: String,
    pub summary: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct EventsResponse {
    pub events: Vec<AgentEvent>,
    /// 下次拉取要带的游标（= 本次最后一条事件 id）。没有新事件时原样返回入参；
    /// 不传 `since` 时返回「对齐到此刻」的游标，**一定非空**（见文件头「游标语义」）。
    pub cursor: Option<Uuid>,
    /// 当前后端自身版本（如 `v2026.10.12`）。projecty 用来比对自己落后了多少。
    /// 加 skip_serializing_if 让老版本 projecty 拿到空字段也能正常忽略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_version: Option<&'static str>,
    /// 后端对 projecty 的最低版本要求。低于此值 = 需要升级。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_projecty_version: Option<&'static str>,
    /// 是否**强制更新**：后端加了破坏性变更，旧版 projecty 必须升级否则拒绝工作。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force_update: Option<bool>,
    /// **这把 API Key 在 `api_keys` 表里的 id** = 这个连接在后端的稳定标识。
    ///
    /// projecty 拿它显示/自检「我以哪个身份在跑」。⚠️ 拉活动流（`/agent/activity`）
    /// **不靠它过滤** —— 服务端直接用认证出来的 `CurrentUser.api_key_id`，
    /// 客户端传不了别人的 id。非 API Key 认证（网页会话 / dev 身份）时为 `None`。
    /// 老版本 projecty 会忽略这个多出来的字段（serde 默认不收未知字段就报错）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_id: Option<Uuid>,
}

/// 长轮询：没有新事件就挂住，直到超时或出现新事件。
pub async fn fetch(db: &DatabaseConnection, current_user: &CurrentUser, query: &EventsQuery) -> Result<EventsResponse, sea_orm::DbErr> {
    let wait = query.wait.unwrap_or(DEFAULT_WAIT_SECS).min(MAX_WAIT_SECS);
    let deadline = Instant::now() + Duration::from_secs(wait);

    // 首次（不传 since）：对齐到「当前最新一条」，不回放历史。
    // 该用户还没有任何通知时 latest_id 返回 None，此时 load_once(None) 也不会漏掉
    // 「对齐之后」才出现的第一条 —— 因为那一刻表里对他就是空的。
    let mut cursor: Option<Uuid> = match query.since {
        Some(c) => Some(c),
        // ⚠️ 这里**必须**给一个非空游标：`latest_id` 返回 None（该用户还没有任何任务类通知）
        //    时现造一个「此刻」的 uuid v7 顶上。否则客户端手里永远是空的，下次仍「不传 since」
        //    ⇒ 服务端再对齐一次 ⇒ 两次请求之间产生的事件被静默跳过（见文件头「游标语义」）。
        //    这个 id 在表里没有对应行，`load_once` 会走「按内嵌时间戳兜底」的分支。
        None => Some(latest_id(db, current_user.user_id).await?.unwrap_or_else(Uuid::now_v7)),
    };

    loop {
        let events = load_once(db, current_user.user_id, cursor).await?;
        if !events.is_empty() {
            cursor = Some(events[events.len() - 1].id);
            return Ok(version_response(events, cursor, current_user.api_key_id));
        }
        if Instant::now() >= deadline {
            return Ok(version_response(Vec::new(), cursor, current_user.api_key_id));
        }
        tokio::time::sleep(Duration::from_millis(POLL_STEP_MS)).await;
    }
}

/// 「这条通知进不进可执行事件集」—— **判据只有一份**，在
/// `notifications::service::actionable_condition()`（UI 的「需要处理」列表共用它）。
///
///⚠️ `latest_id`（对齐游标）与 `load_once`（取事件）**必须用同一个判据**，
/// 否则「对齐到最新」会对到一条不会被取走的行上，把真正该拉的事件挡在门外。
fn actionable_notification() -> Condition {
    notifications_service::actionable_condition()
}

/// 在 EventsResponse 里带上后端版本信息 —— agentd 每次 poll 都能拿到，
/// 零额外请求就自动做版本比对。
fn version_response(events: Vec<AgentEvent>, cursor: Option<Uuid>, api_key_id: Option<Uuid>) -> EventsResponse {
    // dev 版本没可比性（两边都是 dev 时等于「没配发布流水线」），
    // 干脆跳过这些字段，让 agentd 忽略版本检查。
    if projecty_config::SERVER_VERSION == "dev" {
        return EventsResponse {
            events,
            cursor,
            server_version: None,
            min_projecty_version: None,
            force_update: None,
            api_key_id,
        };
    }
    EventsResponse {
        events,
        cursor,
        server_version: Some(projecty_config::SERVER_VERSION),
        min_projecty_version: Some(projecty_config::MIN_PROJECTY_VERSION),
        force_update: Some(projecty_config::FORCE_PROJECTY_UPDATE),
        api_key_id,
    }
}

/// 该用户最新一条（可执行）通知的 id（没有则 None）。
async fn latest_id(db: &DatabaseConnection, user_id: Uuid) -> Result<Option<Uuid>, sea_orm::DbErr> {
    Ok(notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(user_id))
        .filter(actionable_notification())
        .order_by_desc(notifications::Column::CreatedAt)
        .order_by_desc(notifications::Column::Id)
        .one(db)
        .await?
        .map(|m| m.id))
}

/// 查一次。cursor 为 None（该用户还没有任何任务类通知）时返回表头，
/// 让「对齐之后」才出现的第一条能被拿到。
async fn load_once(db: &DatabaseConnection, user_id: Uuid, cursor: Option<Uuid>) -> Result<Vec<AgentEvent>, sea_orm::DbErr> {
    let mut cond = Condition::all().add(notifications::Column::UserId.eq(user_id)).add(actionable_notification());

    if let Some(c) = cursor {
        // 游标行还在就按 (created_at, id) 复合比较。
        let cursor_cond = match notifications::Entity::find_by_id(c).one(db).await? {
            Some(row) => Condition::any()
                .add(notifications::Column::CreatedAt.gt(row.created_at))
                .add(Condition::all().add(notifications::Column::CreatedAt.eq(row.created_at)).add(notifications::Column::Id.gt(c))),
            // 游标行不在表里：目前只可能是「对齐时现造的此刻游标」（没有任何代码删通知，
            // 表上也没有外键级联）。⚠️ 这时**不能只比 id** —— uuid v7 只有前 48 位是毫秒
            // 时间戳、其余随机，同一毫秒内产生的行完全可能比游标「小」⇒ 只比 id 会漏掉它。
            // 所以解出游标内嵌的毫秒时间戳，用 `created_at >= ts` 兜底：宁可多投（与游标
            // 同一毫秒的行会被重复送出），也不能漏 —— 多投由客户端按 id 去重（agentd 的 Seen）。
            None => match uuid_v7_millis(c) {
                Some(ms) => {
                    let ts = DateTime::<Utc>::from_timestamp_millis(ms as i64).unwrap_or(DateTime::<Utc>::MIN_UTC);
                    Condition::any().add(notifications::Column::CreatedAt.gte(ts)).add(notifications::Column::Id.gt(c))
                }
                // 不是 uuid v7（理论上到不了这里）：只能退回只比 id。
                None => Condition::any().add(notifications::Column::Id.gt(c)),
            },
        };
        cond = cond.add(cursor_cond);
    }

    // 排序必须与游标的 (created_at, id) 复合比较一致，否则「取 N 条」可能漏掉边界行。
    let rows = notifications::Entity::find()
        .filter(cond)
        .order_by_asc(notifications::Column::CreatedAt)
        .order_by_asc(notifications::Column::Id)
        .limit(MAX_EVENTS)
        .all(db)
        .await?;

    Ok(rows
        .into_iter()
        .map(|m| AgentEvent {
            id: m.id,
            event_type: notifications_service::notification_event_type(&m.r#type, m.wiki_id).map(str::to_owned),
            kind: m.r#type,
            project_key: m.project_key,
            task_key: m.task_key,
            wiki_id: m.wiki_id,
            recipient_role: m.recipient_role,
            actor_name: m.actor_name,
            summary: m.summary,
            created_at: m.created_at,
        })
        .collect())
}

/// 从 uuid v7 里解出内嵌的毫秒时间戳（前 48 位，大端）。
///
/// 只用于**兜底**：游标那条记录不在表里时，光比 `id` 会漏掉「与游标同一毫秒」产生的行
/// （uuid v7 除前 48 位外是随机的，同一毫秒内并不单调）。非 v7 的 uuid 返回 `None`，
/// 让调用方退回「只比 id」。
fn uuid_v7_millis(u: Uuid) -> Option<u64> {
    if u.get_version_num() != 7 {
        return None;
    }
    let b = u.as_bytes();
    Some(((b[0] as u64) << 40) | ((b[1] as u64) << 32) | ((b[2] as u64) << 24) | ((b[3] as u64) << 16) | ((b[4] as u64) << 8) | (b[5] as u64))
}

// ── 活动流：这个连接「做了什么」 ───────────────────────────────────────
//
// ⚠️ 为什么要有、以及为什么数据源是 `operation_logs` 而不是 agent 的输出：
//    agent 建文档 / 项目 / 任务**不经过 agentd** —— agentd 只负责拉起本地 CLI，
//    真正写库的是那个 CLI 经 `projecty-mcp` 打的后端 HTTP。所以 agentd 手上只有
//    CLI 的 stdout，而各客户端的输出格式各不相同、还是给终端渲染的，
//    **没法当结构化数据源**。后端这边每次写操作都落一条 `operation_logs`
//    （唯一出口 `audit::writer::insert`），字段齐全
//    （`module` / `action` / `target_type` / `target_id` / `summary` / `diff` …）
//    ⇒ 它就是天然的「实体变更流」。
//
// ⚠️ 为什么按 `api_key_id` 过滤，而不是「时间窗 + `request_source = 'mcp'`」：
//    一台机器可以配多个连接（每个连接一把 Key）并发跑，按时间窗会把两个 agent 的
//    操作混在一条流里、分不出是谁干的。`api_key_id` 就是「哪个连接」的稳定标识
//    （= `api_keys.id`），而且 `(api_key_id, created_at)` 上已经有索引
//    （迁移 `m20261001_000046`）。
//
// ⚠️ 为什么不用 `page` / `page_size`：`operation_logs` 是**一直追加**的表，新数据从
//    「最新」那端插进来 ⇒ offset 窗口底下坐着的行会整体往后挪，翻页时既会重复、
//    也会**静默漏掉**一批行。游标锚在具体一条记录上，不漂、不重、不漏。

/// 一次最多回多少条（没传 `limit` 时）。
const DEFAULT_ACTIVITY_LIMIT: u64 = 100;
/// `limit` 上限。agent 批量建任务时一次能刷出几百条，别让它把响应撑爆。
const MAX_ACTIVITY_LIMIT: u64 = 200;

#[derive(Debug, Deserialize)]
pub struct ActivityQuery {
    /// 游标：上次拿到的**最后一条**的 `id`。
    ///
    /// - **传**：只回 `id > since_id` 的（增量）。
    /// - **不传**：回**最近** `limit` 条（最新的一批），让「刚打开执行视图」就有内容可看。
    ///
    /// ⚠️ `operation_logs.id` 是 uuid v7（前 48 位毫秒时间戳）⇒「比 id 大」天然等于
    ///    「比它晚」。而且 `id` 是**严格全序**，`id > cursor` 与 `ORDER BY id` 完全一致，
    ///    不需要像通知表那样再拿 `created_at` 兜底（那边是因为游标可能是「现造的此刻
    ///    uuid」、表里没有对应行才要兜底；这里游标**永远来自真实行**）。
    pub since_id: Option<Uuid>,
    /// 一次最多回几条。默认 100，上限 200。
    pub limit: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct ActivityResponse {
    /// **按时间正序**（旧 → 新）。客户端直接 append 即可，不用自己排。
    pub items: Vec<OperationLogView>,
    /// 下次请求要带的 `since_id`（= 本次最后一条的 id）。
    /// 本次没有新数据时**原样返回入参**，客户端不会因此丢位置。
    pub cursor: Option<Uuid>,
    /// 本次结果被 `limit` 截断了。
    /// - 传了 `since_id`：**还有更新的没取完** ⇒ 客户端应立刻用新 `cursor` 再拉一次。
    /// - 没传 `since_id`：还有更早的历史。本接口只往前，**不必**据此循环。
    pub has_more: bool,
}

/// 活动流查询失败。
///
/// ⚠️ `NotApiKey` 单独一档：网页会话（JWT）没有「这个连接」可言，那是**调用方用错了身份**，
/// 不能和「服务端出错」混成一个 500 —— 否则界面上会显示成「后端崩了」。
#[derive(Debug)]
pub enum ActivityError {
    NotApiKey,
    Internal(String),
}

impl std::fmt::Display for ActivityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotApiKey => write!(f, "这个接口要用 API Key 认证（网页会话没有「连接」可言）"),
            Self::Internal(e) => write!(f, "{e}"),
        }
    }
}

impl From<sea_orm::DbErr> for ActivityError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<audit_service::AuditError> for ActivityError {
    fn from(e: audit_service::AuditError) -> Self {
        Self::Internal(e.to_string())
    }
}

/// agent 完成一轮代码工作后声明归属的请求体。
#[derive(Debug, Deserialize)]
pub struct ReportCodeWorkRequest {
    /// 归属任务 key，如 PROJ-42。agent 自己找活时从 get_task 等工具拿到。
    pub task_key: String,
    /// 已推送的 commit hash，作幂等键。为空则记为描述性工作声明、不参与幂等。
    #[serde(default)]
    pub commit_hash: Option<String>,
    /// 变更摘要（给人看：做了什么）。
    #[serde(default)]
    pub summary: String,
    /// 可选：分支名 / 改动文件数，进审计快照。
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub files_changed: Option<i32>,
}

#[derive(Debug, Serialize)]
pub struct ReportCodeWorkResponse {
    pub log_id: Uuid,
    /// 同一 commit 重复声明时为 true（幂等命中，未新建记录）。
    pub duplicate: bool,
}

/// 声明代码工作归属失败。
#[derive(Debug)]
pub enum ReportCodeWorkError {
    /// 这个接口要用 API Key 认证。
    ApiKeyRequired,
    /// task_key 不存在。
    TaskNotFound,
    /// 对该任务所在项目无访问权。
    Forbidden,
    /// 必填字段不合法（空 task_key 等）。
    InvalidInput(String),
    Internal(String),
}

impl std::fmt::Display for ReportCodeWorkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ApiKeyRequired => write!(f, "这个接口要用 API Key 认证"),
            Self::TaskNotFound => write!(f, "任务不存在"),
            Self::Forbidden => write!(f, "对这条任务没有访问权"),
            Self::InvalidInput(e) => write!(f, "{e}"),
            Self::Internal(e) => write!(f, "{e}"),
        }
    }
}

impl From<sea_orm::DbErr> for ReportCodeWorkError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::Internal(e.to_string())
    }
}

/// agent 声明「本轮代码工作归属某条任务」。
///
/// 这是代码共享方案里agent 自己找活时唯一能拿到归属的信号源：它读过哪些任务、
/// 改了什么代码只有它自己知道，结构化声明比扫 commit message 字符串强。
///
/// 幂等：`commit_hash` 非空时靠部分唯一索引 `idx_operation_logs_commit_hash` ——
/// 重复声明的 INSERT 撞唯一键，这里捕获后回 `duplicate: true`，不报错给 agent，
/// 但也不新建记录。task_key 找不到 / 无权访问则明确报错，不静默吞。
pub async fn report_code_work(
    db: &DatabaseConnection,
    current_user: &CurrentUser,
    req: &ReportCodeWorkRequest,
) -> Result<ReportCodeWorkResponse, ReportCodeWorkError> {
    if current_user.api_key_id.is_none() {
        return Err(ReportCodeWorkError::ApiKeyRequired);
    }
    let task_key = req.task_key.trim();
    if task_key.is_empty() {
        return Err(ReportCodeWorkError::InvalidInput("task_key 不能为空".to_owned()));
    }
    let summary = req.summary.trim();
    if summary.is_empty() {
        return Err(ReportCodeWorkError::InvalidInput("summary 不能为空".to_owned()));
    }

    // 按 task_key 找任务（同时拿到 project_id / task_id）。
    let task = tasks_service::find_task(db, task_key, false)
        .await
        .map_err(|_| ReportCodeWorkError::TaskNotFound)?;

    // 校验 API Key 属主对该项目有读取权，防止把 commit 挂到无权任务上。
    let role = authz::effective_project_role(db, current_user.system_role, current_user.user_id, task.project_id).await?;
    if !role.can_read_project() {
        return Err(ReportCodeWorkError::Forbidden);
    }

    // 审计快照：把 branch / files_changed 原样带进 input_snapshot（output_snapshot 用途不同）。
    let mut snapshot = serde_json::Map::new();
    if let Some(b) = &req.branch {
        snapshot.insert("branch".to_owned(), serde_json::Value::String(b.clone()));
    }
    if let Some(n) = req.files_changed {
        snapshot.insert("files_changed".to_owned(), serde_json::json!(n));
    }
    let snapshot_value = if snapshot.is_empty() { None } else { Some(serde_json::Value::Object(snapshot)) };

    let params = crate::modules::audit::writer::AuditLogParams {
        module: "code",
        action: "commit".to_owned(),
        project_id: Some(task.project_id),
        task_id: Some(task.id),
        target_type: "task".to_owned(),
        target_id: Some(task.id),
        summary: summary.to_owned(),
        diff: None,
        snapshot: snapshot_value,
        output_snapshot: None,
        result: None,
    };

    let clean_hash = req.commit_hash.as_ref().map(|h| h.trim().to_owned()).filter(|h| !h.is_empty());
    match &clean_hash {
        Some(hash) => match crate::modules::audit::writer::insert_code_commit(db, current_user, params, hash).await {
            Ok(id) => Ok(ReportCodeWorkResponse { log_id: id, duplicate: false }),
            // 唯一键冲突（23505）= 同一 commit 已声明过，幂等命中。
            Err(e) if is_unique_violation(&e) => Ok(ReportCodeWorkResponse {
                log_id: Uuid::nil(),
                duplicate: true,
            }),
            Err(e) => Err(ReportCodeWorkError::Internal(e.to_string())),
        },
        None => {
            // 没给 commit hash：走通用 insert（commit_hash 列落 NULL），允许多条。
            let id = crate::modules::audit::writer::insert(db, current_user, params).await?;
            Ok(ReportCodeWorkResponse { log_id: id, duplicate: false })
        }
    }
}

/// SeaORM 的 DbErr 里唯一键冲突在底层是 sqlx 错误，code 23505（Postgres）。
fn is_unique_violation(e: &sea_orm::DbErr) -> bool {
    let text = format!("{e:?}");
    text.contains("23505") || text.contains("unique") || text.contains("Unique")
}

/// `limit` 归一化：不传给默认值，越界夹到 `[1, MAX]`。
///
/// ⚠️ 用 `clamp` 而不是「超了就报错」：拉活动流是**轮询**，
///    为一个越界的 limit 让整条链断掉不值。
fn activity_limit(raw: Option<u64>) -> u64 {
    raw.unwrap_or(DEFAULT_ACTIVITY_LIMIT).clamp(1, MAX_ACTIVITY_LIMIT)
}

/// 拉「这个连接干了什么」的增量流。
///
/// 过滤条件**只有一条**：`api_key_id = 认证出来的那把 Key`。
/// 客户端传不了别人的 id ⇒ 一把 Key 只能看到自己干的事，没有越权读别人活动的口子。
pub async fn fetch_activity(db: &DatabaseConnection, current_user: &CurrentUser, query: &ActivityQuery) -> Result<ActivityResponse, ActivityError> {
    let Some(api_key_id) = current_user.api_key_id else {
        return Err(ActivityError::NotApiKey);
    };
    let limit = activity_limit(query.limit);
    let base = operation_logs::Entity::find().filter(operation_logs::Column::ApiKeyId.eq(api_key_id));

    // 多取一条用来判断「截断了没有」。
    let (rows, has_more) = match query.since_id {
        // 增量：取游标之后**最早**的一批（正序）—— 截断掉的那头是「更新的还没取完」。
        Some(since) => {
            let mut rows = base
                .filter(operation_logs::Column::Id.gt(since))
                .order_by_asc(operation_logs::Column::Id)
                .limit(limit + 1)
                .all(db)
                .await?;
            let more = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            (rows, more)
        }
        // 首次：取**最新**的一批（倒序），再翻成正序。
        // ⚠️ 倒序下「最旧的」排在最末 ⇒ 多取的那条也在最末，`truncate` 砍掉的正是它。
        //    先 `reverse` 再截就砍错头了。
        None => {
            let mut rows = base.order_by_desc(operation_logs::Column::Id).limit(limit + 1).all(db).await?;
            let more = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            rows.reverse();
            (rows, more)
        }
    };

    // 没有新数据时把游标原样还回去 —— 客户端不会因此丢位置、下次也不会从头再来。
    let cursor = rows.last().map(|r| r.id).or(query.since_id);

    // ⚠️ 复用审计模块的 enrich 管道：`task_key` / `task_title` / `project_name` /
    //    `from_status_name → to_status_name` / `human_summary` / `diff_display`
    //    都是它**在读的时候** resolve 出来的（历史日志也照样生效）——
    //    界面直接渲染，不用自己拿 UUID 再查一遍。
    let items = audit_service::enrich_logs(db, rows).await?;

    Ok(ActivityResponse { items, cursor, has_more })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手搓一个 uuid v7：前 6 字节是毫秒时间戳（大端），第 7 字节高 4 位是版本号。
    fn v7_with_millis(ms: u64) -> Uuid {
        let mut b = [0u8; 16];
        b[0] = (ms >> 40) as u8;
        b[1] = (ms >> 32) as u8;
        b[2] = (ms >> 24) as u8;
        b[3] = (ms >> 16) as u8;
        b[4] = (ms >> 8) as u8;
        b[5] = ms as u8;
        b[6] = 0x70; // version 7
        b[8] = 0x80; // variant 10xx
        Uuid::from_bytes(b)
    }

    #[test]
    fn uuid_v7_millis_decodes_the_embedded_timestamp() {
        let ms: u64 = 1_700_000_000_123;
        assert_eq!(uuid_v7_millis(v7_with_millis(ms)), Some(ms));
        assert_eq!(uuid_v7_millis(v7_with_millis(0)), Some(0));
    }

    #[test]
    fn uuid_v7_millis_rejects_non_v7() {
        // v4 不是时间有序的，解出来没有意义 —— 必须返回 None，让调用方退回「只比 id」。
        assert_eq!(uuid_v7_millis(Uuid::new_v4()), None);
    }

    #[test]
    fn now_v7_carries_the_current_wall_clock() {
        // 兜底比较的前提是「游标里的时间戳 ≈ 对齐那一刻」。这条钉住 now_v7 确实带当前时间，
        // 否则 `created_at >= ts` 会整体偏掉、把该给的事件挡在门外。
        let now_ms = Utc::now().timestamp_millis() as u64;
        let got = uuid_v7_millis(Uuid::now_v7()).expect("now_v7 必须是 v7");
        assert!(got <= now_ms + 1_000 && got + 1_000 >= now_ms, "now_v7 内嵌时间戳 {got} 与当前 {now_ms} 相差过大");
    }

    #[test]
    fn now_v7_is_time_ordered() {
        let a = uuid_v7_millis(Uuid::now_v7()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        let b = uuid_v7_millis(Uuid::now_v7()).unwrap();
        assert!(b > a, "后生成的 now_v7 时间戳应更大（{b} vs {a}）");
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn limit_defaults_and_clamps() {
        assert_eq!(activity_limit(None), DEFAULT_ACTIVITY_LIMIT);
        // 0 条没意义（等于「什么都别给我」），夹到 1
        assert_eq!(activity_limit(Some(0)), 1);
        assert_eq!(activity_limit(Some(50)), 50);
        assert_eq!(activity_limit(Some(MAX_ACTIVITY_LIMIT)), MAX_ACTIVITY_LIMIT);
        // 越界不报错，夹到上限 —— 轮询链路上的参数不该让整条链断掉
        assert_eq!(activity_limit(Some(9999)), MAX_ACTIVITY_LIMIT);
    }

    #[test]
    fn not_api_key_error_is_distinguishable() {
        // 网页会话用这个接口 ⇒ 必须能和「服务端出错」分开（前端要显示不同的话）
        let e = ActivityError::NotApiKey;
        assert!(e.to_string().contains("API Key"), "{e}");
    }
}
