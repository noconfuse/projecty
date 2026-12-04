//! 内置「产品使用手册」:随二进制播种、随版本升级整篇重建、对所有人只读。
//!
//! # 为什么是这套做法
//!
//! 用户部署的是一份**自托管安装包**(`deploy/`),
//! 手册必须跟着包一起走 —— 不能依赖外网、不能让用户自己导入一份 md。
//! 所以正文用 `include_str!` 编进二进制,启动时按需写进知识库:
//! 用户看到的是一篇**正常的 wiki 文档**(能搜、能看、能多人协同同步、能被 Agent 读到),
//! 但**改不动**(判据在 `service::is_builtin_readonly`)。
//!
//! # 四条不能省的约束(每条都对应一种踩过的坑)
//!
//! 1. **认领靠 `wikis.builtin_key`,不靠标题/目录。** 靠名字认内置文档必然失效 ——
//!    而认不出来的后果是「升级时重建不了手册」(手册停在旧版)或「误重建用户的文档」。
//! 2. **判「要不要重建」靠比正文,不靠版本号。** `CARGO_PKG_VERSION` 常年是 `0.1.0`
//!    (发布脚本只用日期打镜像 tag,不 bump 它),拿它当版本必然漏升级;
//!    而漏升级的表现是「手册停在旧版」且**没有任何报错**。比正文是自维护的:
//!    忘了改版本号也不会错,改了正文就一定重建。
//! 3. **图片不进图床。** 走 `storage` 就要处理引用计数、GC 的引用集、孤儿清理;
//!    而且图床 URL 里是随机 `file_id`(每次重建都变),正文比对就永远不相等、
//!    每次启动都白重建一遍。改成从二进制直接出(见下面的 `manual_asset`):
//!    URL 稳定、零 storage 行、升级时随二进制自动换。
//! 4. **播种必须能在「库里一个用户都没有」时不报错。** 全新离线安装的真实顺序是
//!    「先起容器、`install.sh` 之后才 `admin create`」,而 `wikis.created_by` 是
//!    `REFERENCES users(id)` 硬外键 —— 没属主就插不进去。所以第一次启动会**跳过**,
//!    由 `main.rs::admin` 建完超管后补上。

use chrono::{DateTime, Duration, Utc};
use projecty_entity::{users as users_ent, wiki_crdt, wiki_folders, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use uuid::Uuid;

use super::ast::extract_plain_text;
use super::crdt::{self, encode_state, init_markdown_doc, render_markdown_ast};

/// 手册正文在知识库里的家:一个 `scope='global'` 的目录。
///
/// ⚠️ 目录必须对所有人生效。`folders::list_folders` 的 global 分支**只列「自己建的」目录**
/// (个人目录是「我的」不是「大家的」),所以那里额外放行了「装着内置文档的目录」——
/// 不放行的话手册目录只有播种它的那个账号看得见,而前端侧栏是按 `folder_id` 分组的,
/// 找不到目录节点的文档会**被静默丢掉**(见 `WikiTreeNav.svelte::groupByFolder`)。
pub const MANUAL_FOLDER_NAME: &str = "产品使用手册";

/// 手册图片的 URL 前缀。图片从二进制直接出,不进图床(理由见文件头第 3 条)。
pub const MANUAL_ASSET_PREFIX: &str = "/api/v1/wiki/manual-assets/";

/// 一篇手册页。
struct ManualPage {
    /// 落进 `wikis.builtin_key`(唯一索引),升级时靠它认领旧行
    key: &'static str,
    /// 对外公开页的 URL 段(`/manual/<slug>`),同时落进 `wikis.slug` —— 应用内的
    /// 「复制公开链接」按钮靠它拼地址。⚠️ 与 `key` 不是一回事:`key` 是认领旧行的主键
    /// (改不得),`slug` 是给人看的地址(可以改,但改了旧链接会失效)。
    /// ⚠️ 必须与前端 `frontend/src/lib/manual/pages.ts` 的 slug 一一对应(有测试比对)。
    slug: &'static str,
    title: &'static str,
    markdown: &'static str,
}

/// 正文一律从 `docs/manual/` 取。`include_str!` 在编译期读文件 ⇒
/// **`deploy/docker/backend.Dockerfile` 必须 `COPY docs/manual docs/manual`**,
/// 否则 docker 构建阶段会因为找不到文件直接编译失败。
macro_rules! page {
    ($key:literal, $slug:literal, $title:literal, $file:literal) => {
        ManualPage {
            key: $key,
            slug: $slug,
            title: $title,
            markdown: include_str!(concat!("../../../../docs/manual/", $file)),
        }
    };
}

/// 手册的页序。**数组顺序 = 侧栏里的顺序**(靠写库时把 `last_modified_at` 按序倒推实现,
/// 见 `ensure_builtin_manual`)。标题里的「00 / 01」是给人看的冗余提示 ——
/// 侧栏排序认的是时间戳,不认标题,所以**改标题不会改变顺序,改数组顺序才会**。
///
/// ⚠️ `key` 是**认领旧行的唯一依据**(`wikis_builtin_key_uniq`),所以:
/// **改标题、改文件、改顺序都可以,唯独不要改一个已发布 key 的字面量** ——
/// 改了旧行就认不回来,升级后侧栏里会同时留下旧页和新页。
///
/// 2026-11-14 整本换成任务页版(9 篇),新页一律用 `manual/v2-*` 的新 key:
/// 没有旧行要认领,插新行即可;不再出现在 `PAGES` 里的旧 11 页由
/// `ensure_builtin_manual` 的退休分支软删,不会留在侧栏。新增页继续用新 key。
///
/// ⚠️ 与 `frontend/src/lib/manual/pages.ts::MANUAL_PAGES` 是同一批页面、同样的
///    slug 与顺序(有测试逐项比对)。`docs/manual/*.md` 就是直接编辑的真源
///    (2026-11-17 删掉了旧写作源 `deliverables/manual-v2/` 和 `sync_manual.py`)。
const PAGES: &[ManualPage] = &[
    page!("manual/v2-system", "system", "使用手册 · 00 系统到手", "00-system.md"),
    page!("manual/v2-org", "org", "使用手册 · 01 组织与身份", "01-org.md"),
    page!("manual/v2-project", "project", "使用手册 · 02 立项目", "02-project.md"),
    page!("manual/v2-tasks", "tasks", "使用手册 · 03 拆活", "03-tasks.md"),
    page!("manual/v2-daily", "daily", "使用手册 · 04 每天推进", "04-daily.md"),
    page!("manual/v2-wiki", "wiki", "使用手册 · 05 文档与知识", "05-wiki.md"),
    page!("manual/v2-agent", "agent", "使用手册 · 06 让 Agent 开工", "06-agent.md"),
    page!("manual/v2-governance", "governance", "使用手册 · 07 管住与追溯", "07-governance.md"),
    page!("manual/v2-desktop", "desktop", "使用手册 · 08 桌面助手", "08-desktop.md"),
];

/// 手册图片:名字 → (字节, MIME)。
///
/// 编进二进制而不是传图床,换来三件事:URL 稳定(正文比对才成立)、
/// 零 storage 行(不占引用计数、不进 GC 的引用集)、升级时随二进制一起换。
///
/// 正文里写 `asset:<name>`,`name` 必须在这里;播种时 `render_markdown` 逐个替换,
/// 测试 `every_asset_placeholder_in_pages_exists` 会拦下对不上的名字。
/// 任务页版的 51 张图全是 PNG 界面自截图,按文件名排序,
/// 不再是旧版那批 900px 定宽图,也没有录屏 GIF。
const ASSETS: &[(&str, &[u8], &str)] = &[
    ("agent-guide.png", include_bytes!("../../../../docs/manual/assets/agent-guide.png"), "image/png"),
    ("agent-skills.png", include_bytes!("../../../../docs/manual/assets/agent-skills.png"), "image/png"),
    ("api-key-create.png", include_bytes!("../../../../docs/manual/assets/api-key-create.png"), "image/png"),
    ("api-key-created.png", include_bytes!("../../../../docs/manual/assets/api-key-created.png"), "image/png"),
    ("api-keys.png", include_bytes!("../../../../docs/manual/assets/api-keys.png"), "image/png"),
    ("approvals.png", include_bytes!("../../../../docs/manual/assets/approvals.png"), "image/png"),
    ("audit-list.png", include_bytes!("../../../../docs/manual/assets/audit-list.png"), "image/png"),
    ("audit-rules.png", include_bytes!("../../../../docs/manual/assets/audit-rules.png"), "image/png"),
    ("audit-traces.png", include_bytes!("../../../../docs/manual/assets/audit-traces.png"), "image/png"),
    ("department-detail.png", include_bytes!("../../../../docs/manual/assets/department-detail.png"), "image/png"),
    ("departments.png", include_bytes!("../../../../docs/manual/assets/departments.png"), "image/png"),
    ("desktop-bot.png", include_bytes!("../../../../docs/manual/assets/desktop-bot.png"), "image/png"),
    ("desktop-connection.png", include_bytes!("../../../../docs/manual/assets/desktop-connection.png"), "image/png"),
    ("desktop-home.png", include_bytes!("../../../../docs/manual/assets/desktop-home.png"), "image/png"),
    ("desktop-schedule.png", include_bytes!("../../../../docs/manual/assets/desktop-schedule.png"), "image/png"),
    ("desktop-settings.png", include_bytes!("../../../../docs/manual/assets/desktop-settings.png"), "image/png"),
    ("desktop-skills.png", include_bytes!("../../../../docs/manual/assets/desktop-skills.png"), "image/png"),
    ("desktop-unattended.png", include_bytes!("../../../../docs/manual/assets/desktop-unattended.png"), "image/png"),
    ("desktop-workspace.png", include_bytes!("../../../../docs/manual/assets/desktop-workspace.png"), "image/png"),
    ("invite-modal.png", include_bytes!("../../../../docs/manual/assets/invite-modal.png"), "image/png"),
    ("kill-switch.png", include_bytes!("../../../../docs/manual/assets/kill-switch.png"), "image/png"),
    ("my-tasks.png", include_bytes!("../../../../docs/manual/assets/my-tasks.png"), "image/png"),
    ("project-create.png", include_bytes!("../../../../docs/manual/assets/project-create.png"), "image/png"),
    ("project-fields.png", include_bytes!("../../../../docs/manual/assets/project-fields.png"), "image/png"),
    ("project-members.png", include_bytes!("../../../../docs/manual/assets/project-members.png"), "image/png"),
    ("project-milestones.png", include_bytes!("../../../../docs/manual/assets/project-milestones.png"), "image/png"),
    ("project-periods.png", include_bytes!("../../../../docs/manual/assets/project-periods.png"), "image/png"),
    ("project-statuses.png", include_bytes!("../../../../docs/manual/assets/project-statuses.png"), "image/png"),
    ("project-transitions.png", include_bytes!("../../../../docs/manual/assets/project-transitions.png"), "image/png"),
    ("projects.png", include_bytes!("../../../../docs/manual/assets/projects.png"), "image/png"),
    ("smtp-settings.png", include_bytes!("../../../../docs/manual/assets/smtp-settings.png"), "image/png"),
    ("task-activity.png", include_bytes!("../../../../docs/manual/assets/task-activity.png"), "image/png"),
    ("task-board.png", include_bytes!("../../../../docs/manual/assets/task-board.png"), "image/png"),
    ("task-chain.png", include_bytes!("../../../../docs/manual/assets/task-chain.png"), "image/png"),
    ("task-create.png", include_bytes!("../../../../docs/manual/assets/task-create.png"), "image/png"),
    ("task-deps.png", include_bytes!("../../../../docs/manual/assets/task-deps.png"), "image/png"),
    ("task-import.png", include_bytes!("../../../../docs/manual/assets/task-import.png"), "image/png"),
    ("task-props.png", include_bytes!("../../../../docs/manual/assets/task-props.png"), "image/png"),
    ("task-subtasks.png", include_bytes!("../../../../docs/manual/assets/task-subtasks.png"), "image/png"),
    ("task-worklog.png", include_bytes!("../../../../docs/manual/assets/task-worklog.png"), "image/png"),
    ("user.png", include_bytes!("../../../../docs/manual/assets/user.png"), "image/png"),
    ("users-create.png", include_bytes!("../../../../docs/manual/assets/users-create.png"), "image/png"),
    ("webhook-create.png", include_bytes!("../../../../docs/manual/assets/webhook-create.png"), "image/png"),
    ("wiki-editor.png", include_bytes!("../../../../docs/manual/assets/wiki-editor.png"), "image/png"),
    ("wiki-folder.png", include_bytes!("../../../../docs/manual/assets/wiki-folder.png"), "image/png"),
    ("wiki-home.png", include_bytes!("../../../../docs/manual/assets/wiki-home.png"), "image/png"),
    ("wiki-link.png", include_bytes!("../../../../docs/manual/assets/wiki-link.png"), "image/png"),
    ("wiki-perms.png", include_bytes!("../../../../docs/manual/assets/wiki-perms.png"), "image/png"),
    ("wiki-templates.png", include_bytes!("../../../../docs/manual/assets/wiki-templates.png"), "image/png"),
    ("wiki-versions.png", include_bytes!("../../../../docs/manual/assets/wiki-versions.png"), "image/png"),
];

fn asset_url(name: &str) -> String {
    format!("{MANUAL_ASSET_PREFIX}{name}")
}

/// 正文里图片写 `![说明](asset:kanban.png)`,播种时替换成真实 URL。
///
/// 为什么不直接在正文里写 URL:URL 由路由决定,写死就变成「改路由要改正文」;
/// 而占位符能让「这张图到底有没有进资产表」在播种时一眼看出来(见下面的 warn)。
fn render_markdown(source: &str) -> String {
    let mut out = source.to_owned();
    for (name, _, _) in ASSETS {
        out = out.replace(&format!("asset:{name}"), &asset_url(name));
    }
    out
}

/// 与 `service::create` 同口径:标题 + 正文纯文本。
fn search_text(title: &str, ast: &serde_json::Value) -> String {
    format!("{} {}", title, extract_plain_text(ast)).trim().to_owned()
}

// ---------- 播种 ----------

/// 手册页的时间戳:侧栏、知识库首页、编辑器页头都按 `last_modified_at` 排序/展示,
/// 所以**页序就是时间戳顺序**。
///
/// ⚠️ 但时间戳不能取「本次播种的时刻」:升级时只有**改动过**的那几页会被重写,
///    它们会拿到最新的时间戳、**跳到列表最前面**,把页序打乱
///    (例如只改了第 4 篇,列表就变成 04、01、02、03、05…)。
///    所以锚在一个**所有页共享、且永不再变**的时刻上,按页序倒推:
///    第 0 页 = `anchor + (N-1)` 秒 …… 最后一页 = `anchor`。倒序排下来就是 01 → 10。
///
/// ⚠️ 这个锚**不能是每页自己的 `created_at`**。那样只在一个版本内部自洽:
///    老页面的 `created_at` 是上一版播种的时刻,新加的页面是这一次的时刻,
///    两者相差可能好几天 ⇒ 新页会整体排到老页前面。锚必须是**共享的**,
///    所以取手册目录的 `created_at`(首次播种建出来,之后永远不变)。
fn page_modified_at(anchor: DateTime<Utc>, idx: usize) -> DateTime<Utc> {
    anchor + Duration::seconds((PAGES.len().saturating_sub(1) - idx) as i64)
}

/// 播种入口。幂等:正文没变、目录没变就一个字节都不写。
/// 返回**本次真正重建的页数**(0 = 无需改动;退休单独打日志,不计入),调用方据此打日志。
pub async fn ensure_builtin_manual(db: &DatabaseConnection) -> Result<usize, DbErr> {
    let Some(owner) = seeding_owner(db).await? else {
        // 全新离线安装会走到这里(容器先起、管理员后建)。**不报错**:
        // 这不是故障,是正常的中间态,`main.rs::admin` 建完超管会再调一次。
        tracing::info!("builtin manual: 库里还没有用户,跳过播种(建好管理员后会补上)");
        return Ok(0);
    };

    let txn = db.begin().await?;
    let now = Utc::now();
    let (folder_id, anchor) = ensure_folder(&txn, owner, now).await?;

    let mut rebuilt = 0usize;
    for (idx, page) in PAGES.iter().enumerate() {
        let want = render_markdown(page.markdown);
        if want.contains("asset:") {
            // 认不出的占位符:那几张图会显示成坏链,但整本手册照常播进去 ——
            // 少一张图比「因为一张图导致整本手册进不去」好。看到这行日志就去补 ASSETS。
            tracing::warn!(page = page.key, "内置手册正文里有资产表里没有的图片占位符");
        }
        // ⚠️ 故意**不过滤 deleted_at**:内置文档被软删时,这里查不到就会去 INSERT
        //    一条同 builtin_key 的新行,撞唯一索引直接报错。查到就恢复它。
        let existing = wikis::Entity::find().filter(wikis::Column::BuiltinKey.eq(page.key)).one(&txn).await?;
        let changed = match existing {
            Some(w) => sync_page(&txn, w, page, &want, folder_id, anchor, owner, idx).await?,
            None => {
                insert_page(&txn, page, &want, folder_id, anchor, owner, now, idx).await?;
                true
            }
        };
        if changed {
            rebuilt += 1;
        }
    }
    // 退休：不再出现在 `PAGES` 里的内置页（某版本删掉的一章）**软删**掉。
    //
    // ⚠️ 不退休就会留下孤儿：内置文档对任何人不可写（`service::is_builtin_readonly`），
    //    连超管都删不掉 ⇒ 只能在「产品使用手册」目录里一直挂着，没人能清。
    //    所以「删掉一页」必须由这里兜底，不能只从 `PAGES` 里拿掉。
    // ⚠️ 退休**不计入返回值**（返回值是「重建的页数」，`main.rs` 那行日志念的就是它）——
    //    单独打一行，免得「重建 0 篇」和「退休 7 篇」混成同一个数字。
    let live: Vec<&str> = PAGES.iter().map(|p| p.key).collect();
    let mut retired = 0usize;
    for stale in wikis::Entity::find()
        .filter(wikis::Column::BuiltinKey.is_not_null())
        .filter(wikis::Column::DeletedAt.is_null())
        .all(&txn)
        .await?
    {
        if let Some(key) = stale.builtin_key.as_deref() {
            if !live.contains(&key) {
                let mut row: wikis::ActiveModel = stale.into();
                row.deleted_at = Set(Some(now));
                row.update(&txn).await?;
                retired += 1;
            }
        }
    }
    if retired > 0 {
        tracing::info!(retired, "builtin manual retired stale pages");
    }
    txn.commit().await?;
    Ok(rebuilt)
}

/// 内置文档的属主。`wikis.created_by` 与 `wiki_folders.created_by` 都是
/// `REFERENCES users(id)` 硬外键,必须给一个真实存在的用户(不能用 nil UUID)。
///
/// 优先最早的超管:`install.sh` 建的就是它,而且它不会随业务变动被删。
async fn seeding_owner(db: &DatabaseConnection) -> Result<Option<Uuid>, DbErr> {
    if let Some(u) = users_ent::Entity::find()
        .filter(users_ent::Column::SystemRole.eq("super_admin"))
        .filter(users_ent::Column::DeletedAt.is_null())
        .order_by_asc(users_ent::Column::CreatedAt)
        .one(db)
        .await?
    {
        return Ok(Some(u.id));
    }
    Ok(users_ent::Entity::find()
        .filter(users_ent::Column::DeletedAt.is_null())
        .order_by_asc(users_ent::Column::CreatedAt)
        .one(db)
        .await?
        .map(|u| u.id))
}

/// 找到(或建出)手册目录。按 (scope='global', scope_id IS NULL, name, created_by) 认 ——
/// 全局目录在 Postgres 里 `UNIQUE(scope, scope_id, name)` 因 `scope_id` 为 NULL 而**不生效**
/// (NULL 互不相等),所以同名目录可以并存,必须带上 created_by 才不会认错别人的。
///
/// 返回 `(id, created_at)`:`created_at` 是页序时间戳的**共享锚**(见 `page_modified_at`)——
/// 目录在首次播种时建出来,之后永远不变,所以跨版本加页也不会打乱顺序。
async fn ensure_folder(txn: &DatabaseTransaction, owner: Uuid, now: DateTime<Utc>) -> Result<(Uuid, DateTime<Utc>), DbErr> {
    let existing = wiki_folders::Entity::find()
        .filter(wiki_folders::Column::Scope.eq("global"))
        .filter(wiki_folders::Column::ScopeId.is_null())
        .filter(wiki_folders::Column::Name.eq(MANUAL_FOLDER_NAME))
        .filter(wiki_folders::Column::CreatedBy.eq(owner))
        .one(txn)
        .await?;
    if let Some(f) = existing {
        return Ok((f.id, f.created_at));
    }
    let id = Uuid::now_v7();
    wiki_folders::ActiveModel {
        id: Set(id),
        name: Set(MANUAL_FOLDER_NAME.to_owned()),
        scope: Set("global".to_owned()),
        scope_id: Set(None),
        created_by: Set(owner),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(txn)
    .await?;
    Ok((id, now))
}

/// `created_at` 取 `now`(每页各自的插入时刻),`last_modified_at` 由**共享锚**按页序倒推 ——
/// 见 `page_modified_at`(锚是目录的 created_at,不是这一页的)。
#[allow(clippy::too_many_arguments)]
async fn insert_page(txn: &DatabaseTransaction, page: &ManualPage, want: &str, folder_id: Uuid, anchor: DateTime<Utc>, owner: Uuid, now: DateTime<Utc>, idx: usize) -> Result<(), DbErr> {
    let doc = init_markdown_doc(want);
    let (crdt_state, state_vector) = encode_state(&doc);
    let ast = render_markdown_ast(&doc);
    let wiki_id = Uuid::now_v7();

    wikis::ActiveModel {
        id: Set(wiki_id),
        scope: Set("global".to_owned()),
        // scope='global' 时 scope_id 必须为 NULL(它是指向 projects 的多态引用,global 下无意义)
        scope_id: Set(None),
        folder_id: Set(Some(folder_id)),
        // public:手册要**全员可读**。放在知识库里但读者不一定是播种它的那个账号,
        // 而 global 的权限只有 visibility='public' 才给全员读(见 service::check_kb_permission)。
        visibility: Set("public".to_owned()),
        kind: Set("markdown".to_owned()),
        title: Set(page.title.to_owned()),
        slug: Set(Some(page.slug.to_owned())),
        content_ast: Set(Some(ast.clone())),
        search_vector: Set(Some(search_text(page.title, &ast))),
        version: Set(1),
        builtin_key: Set(Some(page.key.to_owned())),
        last_modified_by: Set(Some(owner)),
        last_modified_at: Set(page_modified_at(anchor, idx)),
        created_by: Set(owner),
        created_at: Set(now),
        deleted_at: Set(None),
    }
    .insert(txn)
    .await?;

    // ⚠️ 少了这一行,协作入口会直接报「文档不存在」(见 collab.rs 的 get_or_create)
    wiki_crdt::ActiveModel {
        wiki_id: Set(wiki_id),
        crdt_state: Set(crdt_state),
        state_vector: Set(state_vector),
        update_count: Set(0),
        // 内置手册是随二进制发的只读内容，逐行作者对它没有意义（谁也改不了它）
        line_authors: Set(None),
        updated_at: Set(now),
    }
    .insert(txn)
    .await?;
    // 反链输入侧：内置手册与普通文档走**同一张表**，别让「凡是换掉正文都要重建引用」有例外。
    // ⚠️ 返回值（新出现的 @人）**忽略** —— 手册是随二进制播种的，不该给谁发「有人提到了你」。
    let _ = super::service::refresh_references(txn, wiki_id, want).await?;
    Ok(())
}

/// 把已有的一行对齐到当前二进制里的内容。返回是否真的写了库。
///
/// ⚠️ 这里**不碰** `last_modified_at` 的「现在」语义:它按页序锚在**目录的 `created_at`** 上
/// (见 `page_modified_at`),只在和期望值不一致时纠正一次。升级重建正文时也不改它 ——
/// 改了那页就会跳到列表最前面,把页序打乱。
#[allow(clippy::too_many_arguments)]
async fn sync_page(txn: &DatabaseTransaction, w: wikis::Model, page: &ManualPage, want: &str, folder_id: Uuid, anchor: DateTime<Utc>, owner: Uuid, idx: usize) -> Result<bool, DbErr> {
    let expect_modified = page_modified_at(anchor, idx);
    let content_changed = stored_markdown(txn, w.id).await?.as_deref() != Some(want);
    let meta_changed = w.title != page.title
        || w.folder_id != Some(folder_id)
        || w.scope != "global"
        || w.scope_id.is_some()
        || w.visibility != "public"
        || w.builtin_key.as_deref() != Some(page.key)
        || w.slug.as_deref() != Some(page.slug)
        || w.deleted_at.is_some()
        || w.last_modified_at != expect_modified;
    if !content_changed && !meta_changed {
        return Ok(false);
    }

    let mut active: wikis::ActiveModel = w.clone().into();
    active.title = Set(page.title.to_owned());
    active.folder_id = Set(Some(folder_id));
    active.scope = Set("global".to_owned());
    active.scope_id = Set(None);
    active.visibility = Set("public".to_owned());
    active.builtin_key = Set(Some(page.key.to_owned()));
    active.slug = Set(Some(page.slug.to_owned()));
    active.deleted_at = Set(None);
    active.last_modified_by = Set(Some(owner));
    active.last_modified_at = Set(expect_modified);

    if content_changed {
        let doc = init_markdown_doc(want);
        let (crdt_state, state_vector) = encode_state(&doc);
        let ast = render_markdown_ast(&doc);
        active.content_ast = Set(Some(ast.clone()));
        active.search_vector = Set(Some(search_text(page.title, &ast)));
        // bump 版本号:任何还拿着旧 base_version 的写入(Agent / REST 降级保存)
        // 会拿到 409 而不是把旧正文盖回来 —— 与 service::update_content 的乐观锁同口径。
        active.version = Set(w.version + 1);
        active.update(txn).await?;

        let crdt_row = wiki_crdt::Entity::find_by_id(w.id).one(txn).await?;
        if let Some(row) = crdt_row {
            let mut a: wiki_crdt::ActiveModel = row.into();
            a.crdt_state = Set(crdt_state);
            a.state_vector = Set(state_vector);
            a.update_count = Set(0);
            // 手册随版本升级会整篇换内容 ⇒ 旧标注必然错位，一律清成 NULL
            a.line_authors = Set(None);
            a.updated_at = Set(Utc::now());
            a.update(txn).await?;
        } else {
            // 真源丢了(理论上不会)就补一条,别让协作入口一直报「文档不存在」
            wiki_crdt::ActiveModel {
                wiki_id: Set(w.id),
                crdt_state: Set(crdt_state),
                state_vector: Set(state_vector),
                update_count: Set(0),
                line_authors: Set(None),
                updated_at: Set(Utc::now()),
            }
            .insert(txn)
            .await?;
        }
        // 反链输入侧：手册正文整篇换掉 ⇒ 引用行跟着重建（与 service::create / update_content 同款）。
        // ⚠️ 放在 `content_changed` 里面：只改元信息时正文没变，不必删了再插一遍。
        // ⚠️ 返回值（新出现的 @人）**忽略**，理由同 `insert_page`。
        let _ = super::service::refresh_references(txn, w.id, want).await?;
    } else {
        active.update(txn).await?;
    }
    Ok(true)
}

/// 库里那篇文档当前的 markdown 正文。
///
/// `None` 表示「读不出来」——**没有真源行、或真源解码失败**。两种情况都当「必须重建」:
/// 留一段解不出来的真源,比重建一遍差得多。
async fn stored_markdown(txn: &DatabaseTransaction, wiki_id: Uuid) -> Result<Option<String>, DbErr> {
    let Some(row) = wiki_crdt::Entity::find_by_id(wiki_id).one(txn).await? else {
        return Ok(None);
    };
    Ok(crdt::decode_state(&row.crdt_state).ok().map(|doc| crdt::markdown_source(&doc)))
}

/// 装着内置文档的目录 id。给 `folders::list_folders` 的 global 分支用 ——
/// 那个分支只列「自己建的」目录,不放行这些的话手册目录只有播种者一个人看得见。
pub async fn builtin_folder_ids(db: &DatabaseConnection) -> Result<Vec<Uuid>, DbErr> {
    Ok(wikis::Entity::find()
        .filter(wikis::Column::BuiltinKey.is_not_null())
        .filter(wikis::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .filter_map(|w| w.folder_id)
        .collect())
}

/// 这个目录是不是**装着内置文档的那个**(当前只有「产品使用手册」)。
///
/// 判据与 `builtin_folder_ids` 完全一致(目录里有 `builtin_key` 非空、未软删的文档),
/// 只是单点查询 —— 给「内置目录**只能装内置文档**」这条纪律的三个出口用:
///
/// - `folders::ensure_perm`(Write):内置目录不许改名 / 删除。⚠️ 必须写在**创建者与超管的
///   旁路之前** —— 播种者就是创建者,不然他自己照样能改。
/// - `service::create` / `service::update`:不许把文档建进去 / 移进去。用户建不出内置文档,
///   所以这两条实际等于「用户不能往内置目录里放东西」。
///
/// ⚠️ 为什么连「移进去」也要堵:前端侧栏把内置目录从「个人文档」的目录列表里**摘掉了**
/// (`WikiTreeNav.svelte::personalFolders`),而 `groupByFolder` 对「folder_id 指向一个不在
/// 目录列表里的目录」的文档是**静默丢弃**的 ⇒ 真移进去,那篇文档会从侧栏**消失**。
pub async fn is_builtin_folder(db: &DatabaseConnection, folder_id: Uuid) -> Result<bool, DbErr> {
    Ok(wikis::Entity::find()
        .filter(wikis::Column::BuiltinKey.is_not_null())
        .filter(wikis::Column::DeletedAt.is_null())
        .filter(wikis::Column::FolderId.eq(folder_id))
        .one(db)
        .await?
        .is_some())
}

// ---------- 公开出口 ----------

/// 公开手册的一页(不登录也能读)。**只含正文** —— 不带 `scope` / `can_write` / `folder_id`
/// 这类只有登录用户才有意义、也不该外泄的内部字段。
///
/// `media_styles`:正文里图片/音视频的展示尺寸(图片 ratio、音视频定宽),只在 Y.Doc 里、
/// 不进 markdown —— 公开页要还原编辑器里的大小只能靠它。手册(播种 markdown)恒为空表。
#[derive(Debug, serde::Serialize)]
pub struct PublicPage {
    pub id: Uuid,
    pub title: String,
    pub content: String,
    pub media_styles: crdt::MediaStyles,
}

/// 公开手册的**全部**页面,按侧栏同序(`last_modified_at` 倒序 —— 播种时按页序倒推时间戳,
/// 见 `page_modified_at`)。这是**全仓唯一一个不要求登录就能读到知识库内容的出口**。
///
/// 为什么敢公开:手册是随二进制发布的产品文档 —— 只读(判据 `service::is_builtin_readonly`,
/// 对超管也一样)、内容里没有任何用户数据、图片本来就是公开的(见下面的 `manual_asset`)。
/// 判据是 `builtin_key` 非空,所以**除手册外一篇都读不到**:个人 / 部门 / 项目文档
/// 即使被人改成了别的样子也进不来,不存在「某个开关配错就把用户文档挂到公网」的路径。
///
/// 一次把 9 页全给出去,而不是一页一个请求:客户端据此渲染页间目录、
/// 点一下就能翻页,不用为一个目录再打一轮请求;总量比一张截图还小。
pub async fn public_pages(db: &DatabaseConnection) -> Result<Vec<PublicPage>, DbErr> {
    let rows = wikis::Entity::find()
        .filter(wikis::Column::BuiltinKey.is_not_null())
        .filter(wikis::Column::DeletedAt.is_null())
        .order_by_desc(wikis::Column::LastModifiedAt)
        .all(db)
        .await?;

    // 一次取回所有真源行,避免「9 页 = 9 次查询」(这是**匿名可达**的接口,别留 N+1)。
    let ids: Vec<Uuid> = rows.iter().map(|w| w.id).collect();
    let mut sources: std::collections::HashMap<Uuid, (String, crdt::MediaStyles)> = std::collections::HashMap::new();
    if !ids.is_empty() {
        for row in wiki_crdt::Entity::find().filter(wiki_crdt::Column::WikiId.is_in(ids)).all(db).await? {
            // 解码失败 = 这一页给空正文,不让它把整本手册带崩(与 `stored_markdown` 同口径)。
            if let Ok(doc) = crdt::decode_state(&row.crdt_state) {
                sources.insert(row.wiki_id, (crdt::markdown_source(&doc), crdt::extract_media_styles(&doc)));
            }
        }
    }

    Ok(rows
        .into_iter()
        .map(|w| {
            let (content, media_styles) = sources.get(&w.id).cloned().unwrap_or_default();
            PublicPage {
                content,
                media_styles,
                id: w.id,
                title: w.title,
            }
        })
        .collect())
}

/// 公开读一篇**普通文档**:只认 `visibility = 'internet'`,其余一律 `None`。
///
/// ⚠️ 与 `public_pages`(手册)是**两个不同的出口**,别为了「统一」合并:
///    手册那个是「一次拉全部页面」、判据是 `builtin_key`;这个是「按 id 取一篇」、
///    判据是 `visibility`。合并会让公开文档接口顺手把手册也吐出来,
///    也会给手册接口塞进一个它不需要的语义。
///
/// 已删除 / 不存在 / 没开公网 **一律返回 `None`**,由调用方统一 404 ——
/// 区分开等于告诉未登录的人「这个 id 存在,只是没公开」。
pub async fn public_doc(db: &DatabaseConnection, wiki_id: Uuid) -> Result<Option<PublicPage>, DbErr> {
    let Some(wiki) = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .filter(wikis::Column::Visibility.eq("internet"))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let (content, media_styles) = wiki_crdt::Entity::find_by_id(wiki_id)
        .one(db)
        .await?
        .and_then(|row| crdt::decode_state(&row.crdt_state).ok())
        .map(|doc| (crdt::markdown_source(&doc), crdt::extract_media_styles(&doc)))
        .unwrap_or_default();
    Ok(Some(PublicPage {
        id: wiki.id,
        title: wiki.title,
        content,
        media_styles,
    }))
}

// ---------- 图片出口 ----------

fn etag_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(66);
    s.push('"');
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s.push('"');
    s
}

/// `GET /wiki/manual-assets/{name}`
///
/// **故意不要求登录**:`<img src>` 发不出 `Authorization` 头,要鉴权就一张图都显示不出来
/// —— 图床接口也是同一个原因公开的(`wiki/images.rs::image_content`,注释写的是
/// 「file_id 不可猜即访问凭证」)。代价是这几张产品界面截图不登录也能取到。
/// ⚠️ 2026-10-08 起手册**正文**也不再要求登录(见上面的 `public_pages`),两者口径一致了。
/// 名字只认 `ASSETS` 里的白名单,
/// 所以路径里带 `..`、`/` 都只会拿到 404,不存在目录穿越。
pub async fn manual_asset(headers: axum::http::HeaderMap, axum::extract::Path(name): axum::extract::Path<String>) -> Result<axum::response::Response, crate::http::error::AppError> {
    use axum::body::Body;
    use axum::http::{StatusCode, header};

    let Some((bytes, mime)) = ASSETS.iter().find(|(n, _, _)| *n == name).map(|(_, b, m)| (*b, *m)) else {
        return Err(crate::http::error::AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "图片不存在".to_owned(),
        });
    };

    let etag = etag_of(bytes);
    // 客户端已经拿着同一版就回 304,别把几百 KB 的截图重发一遍。
    // ⚠️ 这里**不能**用 immutable / 长 max-age:URL 跨版本是稳定的(正文里写的就是它),
    //    长缓存会让用户升级后仍然看到旧截图。
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return axum::response::Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, etag)
            .body(Body::empty())
            .map_err(|_| crate::http::error::AppError::internal("图片读取暂时不可用"));
    }

    axum::response::Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::ETAG, etag)
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CONTENT_LENGTH, bytes.len().to_string())
        .body(Body::from(bytes))
        .map_err(|_| crate::http::error::AppError::internal("图片读取暂时不可用"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 页序不变式:**页序只由 `idx` 决定,和「这一页是什么时候插进来的」无关。**
    ///
    /// 这条曾经不成立 —— 锚取的是每页自己的 `created_at`,于是「本次升级新加的页」
    /// 会拿到更新的 `created_at`,整体排到老页前面(侧栏变成 03、05、10、01、02…)。
    /// 只在一个版本内部播种时看不出来,跨版本加页才暴露,而且不报错。
    /// 所以这里用一个「模拟老页面」的锚:无论锚多旧,倒序都必须还原成 01 → N。
    #[test]
    fn page_order_follows_index_not_insert_time() {
        let anchor = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let stamps: Vec<DateTime<Utc>> = (0..PAGES.len()).map(|i| page_modified_at(anchor, i)).collect();

        // 严格递减:第 0 页最新,最后一页最旧 —— 侧栏按 last_modified_at 倒序排出来就是页序
        for w in stamps.windows(2) {
            assert!(w[0] > w[1], "页序时间戳必须严格递减,否则侧栏顺序会乱");
        }

        // 单调且彼此不同(同一锚 + 不同 idx ⇒ 不会有并列)
        let mut sorted = stamps.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), PAGES.len(), "每页的时间戳必须互不相同");

        // 换一个更晚的锚,相对顺序不变 —— 这就是「跨版本加页也不乱」的形式化表达
        let later = anchor + Duration::days(400);
        let later_stamps: Vec<DateTime<Utc>> = (0..PAGES.len()).map(|i| page_modified_at(later, i)).collect();
        for i in 1..PAGES.len() {
            assert!(stamps[i - 1] > stamps[i] && later_stamps[i - 1] > later_stamps[i]);
        }
        assert_eq!(later_stamps[0] - later_stamps[PAGES.len() - 1], stamps[0] - stamps[PAGES.len() - 1]);
    }

    /// `key` 是认领旧行的唯一依据(`wikis_builtin_key_uniq`),重复会让升级时直接撞唯一索引。
    #[test]
    fn page_keys_and_asset_names_are_unique() {
        let mut keys: Vec<&str> = PAGES.iter().map(|p| p.key).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "PAGES 里有重复的 builtin_key");

        let mut names: Vec<&str> = ASSETS.iter().map(|(n, _, _)| *n).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "ASSETS 里有重复的文件名");
    }

    /// 前端那份清单（`frontend/src/lib/manual/pages.ts`，负责**对外静态页**）必须与后端
    /// `PAGES`（负责**播种进知识库**）是同一批页面、同样的 slug、同样的顺序。
    ///
    /// 两份清单是刻意的（后端要 `include_str!` 进二进制、前端要 `?raw` 进构建产物，
    /// 没法共用一份），但漂移的后果是「公开手册少一页 / 多一页」而**两端都不报错**。
    /// 所以直接读前端源文件比对 —— 与 `agent_skills/handlers.rs` 那条
    /// `every_role_offered_by_frontend_has_a_skill` 同一个套路。
    #[test]
    fn frontend_manifest_matches_backend_pages() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/src/lib/manual/pages.ts");
        let Ok(src) = std::fs::read_to_string(&path) else {
            // 只拷了后端的构建环境（如 Docker 的 backend 阶段）没有前端源码，跳过即可。
            eprintln!("跳过：读不到 {}", path.display());
            return;
        };
        // 前端写法：`{ slug: 'overview', … }`
        let mut front: Vec<String> = Vec::new();
        for line in src.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("{ slug: '") {
                front.push(rest.split('\'').next().unwrap_or("").to_owned());
            }
        }
        let back: Vec<String> = PAGES.iter().map(|p| p.slug.to_owned()).collect();
        assert!(!front.is_empty(), "没从前端清单解析出任何 slug，写法可能改了");
        assert_eq!(front, back, "前端手册清单与后端 PAGES 不一致（slug 与顺序都要一致）");
    }

    /// 正文里写 `asset:x.png` 而资产表里没有 ⇒ 那几张图在用户那儿是坏链。
    /// 播种时只 `warn`,所以这里必须把「写错了」拦在测试里。
    #[test]
    fn every_asset_placeholder_in_pages_exists() {
        for page in PAGES {
            let rendered = render_markdown(page.markdown);
            assert!(!rendered.contains("asset:"), "{} 里有资产表里没有的图片占位符(会在用户那儿显示成坏链)", page.key);
        }
    }
}
