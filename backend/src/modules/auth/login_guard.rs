//! 登录失败限流：按账号的失败计数 + 定时退避（纯内存态）。
//!
//! ## 为什么按账号、不按 IP
//! 当前服务没有接 `ConnectInfo`（见 `main.rs` 的 `into_make_service`），拿不到可信的
//! 客户端 IP；无网关部署下 `X-Forwarded-For` 也不可信。按账号做不需要碰启动链，
//! 且能挡住「针对某个账号的密码喷洒」。多实例部署时各算各的 —— 当前是单实例，够用。
//!
//! ## 为什么不硬锁账号
//! 只临时退避、不写死锁定：攻击者知道账号名就能用「连续输错」把别人锁在外面（DoS）。
//! 退避到期自动恢复，成功登录立刻清零，把副作用限制在窗口内。
//!
//! ## 时间注入
//! `check` / `record_failure` 都收 `now: Instant`，测试可以用假时间推进，不用 sleep。
//! 生产调用方（`service::login`）传 `Instant::now()`。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 连续失败达到这个次数就开始退避。
pub const MAX_FAILURES: u32 = 5;
/// 退避时长。
pub const LOCK_DURATION: Duration = Duration::from_secs(15 * 60);
/// 超过这个时长没有失败尝试，旧的失败计数作废（避免零散的失败累积成锁定）。
pub const WINDOW: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// 窗口内的连续失败次数（尚未退避）。
    Counting(u32),
    /// 退避中，直到这个时刻。
    LockedUntil(Instant),
}

#[derive(Debug, Clone, Copy)]
struct Attempt {
    state: State,
    /// 本轮第一次失败的时间，用于 WINDOW 过期判定。
    first_failure: Instant,
}

/// 给一次登录尝试的裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 放行这次校验。
    Allow,
    /// 退避中，还需等待这么久；到期时间也一并返回，供错误提示显示。
    RetryAfter(Duration),
}

/// 账号 → 失败状态。用标准库 `Mutex`，临界区只有 HashMap 读写、无 await。
#[derive(Debug, Default)]
pub struct LoginGuard {
    attempts: Mutex<HashMap<String, Attempt>>,
}

impl LoginGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// 校验前调用：账号处于退避期就拒绝，否则放行。
    /// 顺带清理 WINDOW 过期的陈旧条目，避免 Map 无限增长。
    pub fn check(&self, account: &str, now: Instant) -> Verdict {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = attempts.get(account) else {
            return Verdict::Allow;
        };
        let expired = now.duration_since(entry.first_failure) >= WINDOW;
        match entry.state {
            State::LockedUntil(until) if now < until && !expired => Verdict::RetryAfter(until - now),
            // 退避已到期或 WINDOW 过期：清掉旧账，本次放行。
            // 必须在这里重置状态——否则紧接着的错误密码调用 record_failure 会看到
            // 旧的 LockedUntil，误判成仍在退避、把锁白续一段。
            // Counting 状态不能清：那会把 1~4 次的失败计数抹掉，永远锁不上。
            State::LockedUntil(_) => {
                attempts.remove(account);
                Verdict::Allow
            }
            State::Counting(_) if expired => {
                attempts.remove(account);
                Verdict::Allow
            }
            State::Counting(_) => Verdict::Allow,
        }
    }

    /// 登录失败后调用：累加计数，达到阈值则进入退避。
    /// 返回本次调用后该账号的裁决（刚进入退避时会是 `RetryAfter`）。
    pub fn record_failure(&self, account: &str, now: Instant) -> Verdict {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        let entry = attempts.entry(account.to_owned()).or_insert(Attempt {
            state: State::Counting(0),
            first_failure: now,
        });
        // 上一轮已经过期 ⇒ 重新起一轮计数。
        if now.duration_since(entry.first_failure) >= WINDOW {
            *entry = Attempt {
                state: State::Counting(0),
                first_failure: now,
            };
        }
        let count = match entry.state {
            State::Counting(n) => n + 1,
            // 退避期内又来失败（不该发生，check 已挡住）：保持锁定，别延长。
            State::LockedUntil(_) => return Verdict::RetryAfter(LOCK_DURATION),
        };
        if count >= MAX_FAILURES {
            entry.state = State::LockedUntil(now + LOCK_DURATION);
            Verdict::RetryAfter(LOCK_DURATION)
        } else {
            entry.state = State::Counting(count);
            Verdict::Allow
        }
    }

    /// 登录成功后调用：彻底清零，避免「成功一次又立刻进退避」。
    pub fn record_success(&self, account: &str) {
        self.clear(account);
    }

    /// 凭证被权威端重设后调用（管理员建号 / 管理员重置密码 / 本人改密）：
    /// 旧密码已经作废，围绕它累积的失败计数与退避必须一并清掉。
    ///
    /// 不清的后果：账号先被连错 5 次进入退避，随后管理员把密码重置成已知值，
    /// 退避却还在 —— 手里拿着正确密码的人反而登不进去。部署时最容易撞上的顺序是
    /// 「先在登录页试了几次（账号还没建）→ 再跑 seed 灌演示账号」：账号建好了，
    /// seed 的第一次登录却拿到 429 直接崩。
    pub fn clear(&self, account: &str) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        attempts.remove(account);
    }

    /// 当前跟踪的账号数（诊断/测试用）。
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.attempts.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_until_threshold_then_locks() {
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for i in 1..MAX_FAILURES {
            assert_eq!(guard.check("alice", t0), Verdict::Allow);
            assert_eq!(guard.record_failure("alice", t0), Verdict::Allow, "第 {i} 次失败不该锁定");
        }
        assert_eq!(
            guard.record_failure("alice", t0),
            Verdict::RetryAfter(LOCK_DURATION),
            "第 {MAX_FAILURES} 次失败应进入退避"
        );
        assert!(matches!(guard.check("alice", t0), Verdict::RetryAfter(_)), "退避期内必须拒绝");
        // 其他账号不受影响。
        assert_eq!(guard.check("bob", t0), Verdict::Allow);
    }

    #[test]
    fn unlocks_after_lock_duration() {
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for _ in 0..MAX_FAILURES {
            guard.record_failure("alice", t0);
        }
        let just_before = t0 + LOCK_DURATION - Duration::from_secs(1);
        assert!(matches!(guard.check("alice", just_before), Verdict::RetryAfter(_)));
        let at_expiry = t0 + LOCK_DURATION;
        assert_eq!(guard.check("alice", at_expiry), Verdict::Allow, "到期应放行校验");
        // 放行后再次失败从 1 重新计数，而不是接着旧账立刻锁。
        assert_eq!(guard.record_failure("alice", at_expiry), Verdict::Allow);
    }

    #[test]
    fn success_clears_failures() {
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for _ in 0..(MAX_FAILURES - 1) {
            guard.record_failure("alice", t0);
        }
        guard.record_success("alice");
        assert_eq!(guard.len(), 0);
        assert_eq!(guard.record_failure("alice", t0), Verdict::Allow);
        assert_eq!(guard.check("alice", t0), Verdict::Allow);
    }

    #[test]
    fn clear_unlocks_a_locked_account() {
        // 场景：账号先被连错 5 次锁住，随后管理员建号/重置密码 —— 退避必须立刻作废，
        // 否则拿着正确密码的人（或 seed 脚本的第一次登录）只会拿到 429。
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for _ in 0..MAX_FAILURES {
            guard.record_failure("alice", t0);
        }
        assert!(matches!(guard.check("alice", t0), Verdict::RetryAfter(_)));
        guard.clear("alice");
        assert_eq!(guard.check("alice", t0), Verdict::Allow, "凭证重设后必须立刻放行");
        assert_eq!(guard.len(), 0);
    }

    #[test]
    fn stale_failures_expire_by_window() {
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for _ in 0..(MAX_FAILURES - 1) {
            guard.record_failure("alice", t0);
        }
        // WINDOW 之后再来一次失败：旧账作废，重新从 1 算起。
        let later = t0 + WINDOW + Duration::from_secs(1);
        assert_eq!(guard.check("alice", later), Verdict::Allow);
        assert_eq!(guard.record_failure("alice", later), Verdict::Allow);
        assert_eq!(guard.check("alice", later), Verdict::Allow);
    }

    #[test]
    fn locked_entry_does_not_extend_on_extra_failure() {
        let guard = LoginGuard::new();
        let t0 = Instant::now();
        for _ in 0..MAX_FAILURES {
            guard.record_failure("alice", t0);
        }
        let later = t0 + Duration::from_secs(60);
        // 退避中再调 record_failure（例如绕过 check 的路径）：不得把锁延长到 t0+60+15min。
        assert_eq!(guard.record_failure("alice", later), Verdict::RetryAfter(LOCK_DURATION));
        assert_eq!(guard.check("alice", t0 + LOCK_DURATION), Verdict::Allow, "锁应在原到期时间解除");
    }
}
