//! 一次性登录票据 —— 助手内置浏览器「免登录」用。
//!
//! 场景：agentd 里点执行视图的卡片，要在右侧 iframe 打开朴捷的网页端。iframe 是个**新
//! 窗口**（独立 browsing context）：网页端的登录态存在它自己那个窗口的 sessionStorage
//! 里（`projecty.access_token`），新窗口里是空的 ⇒ 直接开就会落在登录页。agentd 手里
//! 只有 API Key，而 Key 写不进另一个 origin 的 storage。让用户在那个小窗口里再登一次
//! 显然不对，所以走这条：
//!
//! ```text
//! agentd（拿着连接的 API Key）
//!   → POST /auth/agent-ticket          换一张 5 分钟、用一次即焚的票
//!   → 打开 /auth/agent?ticket=…&to=/tasks/XXX
//!   → 前端 POST /auth/agent-exchange   拿票换一份正常会话（access + refresh）
//!   → 写 sessionStorage，replaceState 跳到目标页
//! ```
//!
//! # 为什么不是「URL 里直接带 api_key / access_token」
//! 两者都会进浏览器历史、访问日志、屏幕共享。票只能换会话、不能干别的，5 分钟过期、
//! **用过一次就没了** —— 就算被看到，窗口期也极小。
//!
//! # 为什么存在内存里
//! 一张票只活 5 分钟，没必要为它建表。后端单实例部署够用；重启或换副本会失效，
//! 表现是「点卡片又落回登录页」，重新点一次即可（前端每次都会重新换票）。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

/// 一张票能活多久。够慢网络走完「打开页面 + 换会话」，又短到被看到也没用。
pub const TTL_SECONDS: i64 = 300;

struct Ticket {
    user_id: Uuid,
    expires_at: DateTime<Utc>,
}

/// 里面只有一张小表，临界区是一次 insert/remove —— 用同步锁就够，不必上异步锁。
static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 锁中毒也照常用：表里没有「写一半」的中间态，恢复出来接着用是安全的。
fn lock() -> std::sync::MutexGuard<'static, HashMap<String, Ticket>> {
    TICKETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 签一张票。顺手清掉过期的 —— 表就不会无限长。
pub fn issue(user_id: Uuid) -> String {
    issue_with_ttl(user_id, TTL_SECONDS)
}

fn issue_with_ttl(user_id: Uuid, ttl_seconds: i64) -> String {
    let now = Utc::now();
    let mut map = lock();
    map.retain(|_, ticket| ticket.expires_at > now);
    // 两个 v4 拼起来 = 64 个 hex 字符（244 bit 随机），猜不出来。
    let value = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    map.insert(
        value.clone(),
        Ticket {
            user_id,
            expires_at: now + Duration::seconds(ttl_seconds),
        },
    );
    value
}

/// 兑现一张票：**取走**（天然一次性），过期 / 不存在都返回 `None`。
pub fn redeem(ticket: &str) -> Option<Uuid> {
    let now = Utc::now();
    let taken = lock().remove(ticket.trim())?;
    (taken.expires_at > now).then_some(taken.user_id)
}

#[cfg(test)]
mod tests {
    use super::{issue, issue_with_ttl, redeem};
    use uuid::Uuid;

    #[test]
    fn ticket_can_only_be_redeemed_once() {
        let user = Uuid::new_v4();
        let ticket = issue(user);
        assert_eq!(redeem(&ticket), Some(user));
        // 第二次必须失败 —— 否则「一次性」就不成立，票被看到等于永久后门。
        assert_eq!(redeem(&ticket), None);
    }

    #[test]
    fn expired_ticket_is_rejected() {
        let ticket = issue_with_ttl(Uuid::new_v4(), -1);
        assert_eq!(redeem(&ticket), None);
    }

    #[test]
    fn unknown_ticket_is_rejected() {
        assert_eq!(redeem("nope"), None);
        assert_eq!(redeem("  "), None);
    }

    #[test]
    fn tickets_are_unique_and_not_guessable_from_each_other() {
        let user = Uuid::new_v4();
        let a = issue(user);
        let b = issue(user);
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert_eq!(b.len(), 64);
    }
}
