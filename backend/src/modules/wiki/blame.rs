//! 正文的**逐行作者**（git blame 的那一半）。
//!
//! 为什么必须自己记：版本快照存的是**纯文本** markdown，文本里没有作者；
//! 带作者的那份数据（协同文档）我们**只留最新一份**，没有每版历史；而且
//! `yrs 0.27` 的公开接口根本读不出「哪个 item 属于哪个 client」
//! （`Item::id()` 是 pub，但从 `Doc` 到 `Item` 没有任何公开路径 ——
//! `YText::delta()` / `XmlFragment::delta()` 返回的 `Delta` 只有文本和格式；
//! 内部 `BlockIter` 只能从 `ItemPtr` 拿到，而 `ItemPtr` 的字段和 `Branch::start`
//! 都是 `pub(crate)`）。⇒ 「这一行是谁写的」只能**在改动发生的那一刻**记下来。
//!
//! 记录点选在**协作每次 update**：在**同一把写锁内**取 before/after 文本，
//! 这段差异就是这一个 update 造成的，归属不会串到别人的编辑上。
//! （在落库时按「距上次落库的差异」记是不准的 —— 那个窗口里别人也在改。）
//!
//! 本模块是**纯函数 + 一个内存结构**，不碰数据库，便于单测
//! （本仓没有 DB 级测试脚手架，见技能 `projecty-backend-module-completion`）。
//!
//! ⚠️ **行切分必须与前端 `frontend/src/lib/features/wiki/text-diff.ts::splitLines` 完全一致**
//! （统一换行符；末尾那个换行不算多一行）。两边差一行，整份标注就整体错位。

use serde_json::{Value, json};
use uuid::Uuid;

/// 存储格式版本号。改格式时必须 +1（旧值读不出来会退化成「未标注」，不会标错）。
const FORMAT_VERSION: i64 = 1;

/// LCS 动态规划的单元格上限，与前端 `text-diff.ts` 的 `MAX_CELLS` 取同一个值。
/// 超了就退化成「整段删 + 整段加」—— 归属依然是对的（只是不够精细），不会卡住。
const MAX_CELLS: usize = 400_000;

/// 单个 run 的行数上限。纯防御：格式坏了 / 被人塞了脏数据时不要按 `n` 去分配。
const MAX_RUN_LINES: usize = 200_000;

/// 一行的作者。`user` 为 `None` 表示**未标注**（该行早于本功能，或对齐校验没过）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineAuthor {
    pub user: Option<Uuid>,
    /// 这一行最后一次被改动的 unix 秒。`user` 为 `None` 时无意义。
    pub at: Option<i64>,
}

// ---------- 文本切分（必须与前端 splitLines 一致） ----------

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// 按行切。入参必须是 `normalize` 过的文本；**末尾那个换行不算多一行**。
fn split_refs(normalized: &str) -> Vec<&str> {
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<&str> = normalized.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// 行数。与 `split_refs().len()` 同口径。
pub fn line_count(text: &str) -> usize {
    let n = normalize(text);
    split_refs(&n).len()
}

/// FNV-1a 64。自己实现而不用 `DefaultHasher`：后者不保证跨版本/跨进程稳定，
/// 而这个值要落库、要在重启后校验，必须稳定。
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn text_hash(text: &str) -> u64 {
    fnv1a64(normalize(text).as_bytes())
}

// ---------- 行级差异 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Same,
    Add,
    Del,
}

/// `a` → `b` 的行级操作序列。与前端 `diffLines` 同一套做法：
/// 先掐公共前缀/后缀（改一处时省掉绝大部分 DP），只对中间那段跑 LCS。
fn line_ops(a: &[&str], b: &[&str]) -> Vec<Op> {
    let mut head = 0;
    while head < a.len() && head < b.len() && a[head] == b[head] {
        head += 1;
    }
    let mut tail_a = a.len();
    let mut tail_b = b.len();
    while tail_a > head && tail_b > head && a[tail_a - 1] == b[tail_b - 1] {
        tail_a -= 1;
        tail_b -= 1;
    }

    let mut out = Vec::with_capacity(a.len() + b.len());
    for _ in 0..head {
        out.push(Op::Same);
    }

    let mid_a = &a[head..tail_a];
    let mid_b = &b[head..tail_b];
    if mid_a.len() * mid_b.len() > MAX_CELLS {
        for _ in mid_a {
            out.push(Op::Del);
        }
        for _ in mid_b {
            out.push(Op::Add);
        }
    } else {
        out.extend(lcs_ops(mid_a, mid_b));
    }

    for _ in tail_a..a.len() {
        out.push(Op::Same);
    }
    out
}

/// 标准 LCS 回溯。相等取 `Same`，否则往「剩余公共子序列更长」的一侧走
/// （平手时先走 `Del`，与前端 `diffLines` 的 `dp[i+1][j] >= dp[i][j+1]` 一致）。
fn lcs_ops(a: &[&str], b: &[&str]) -> Vec<Op> {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        let mut out = Vec::with_capacity(n + m);
        for _ in 0..n {
            out.push(Op::Del);
        }
        for _ in 0..m {
            out.push(Op::Add);
        }
        return out;
    }

    let mut dp: Vec<Vec<u32>> = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }

    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(Op::Same);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(Op::Del);
            i += 1;
        } else {
            out.push(Op::Add);
            j += 1;
        }
    }
    while i < n {
        out.push(Op::Del);
        i += 1;
    }
    while j < m {
        out.push(Op::Add);
        j += 1;
    }
    out
}

// ---------- 核心：把一次改动记到行作者上 ----------

/// `before` → `after` 这一次改动，按 `user` 更新 `authors`（长度必须与 `before` 逐行对应）。
///
/// - `Same` 行：沿用原来的作者（作者信息跟着行**走**，不跟着位置走）
/// - `Add` 行：记成 `user`
/// - `Del` 行：作者随之丢弃
///
/// 入参与 `before` 对不上（行数不等）时**整份作废**成「未标注」——
/// 宁可不标，也不能标错（错标比不标糟得多）。
pub fn apply_edit(authors: &mut Vec<LineAuthor>, before: &str, after: &str, user: Uuid, at: i64) {
    let nb = normalize(before);
    let na = normalize(after);
    let a = split_refs(&nb);
    let b = split_refs(&na);

    if authors.len() != a.len() {
        *authors = vec![LineAuthor::default(); b.len()];
        return;
    }

    let mine = LineAuthor { user: Some(user), at: Some(at) };
    let mut out: Vec<LineAuthor> = Vec::with_capacity(b.len());
    let mut src = authors.iter().copied();
    for op in line_ops(&a, &b) {
        match op {
            Op::Same => out.push(src.next().unwrap_or_default()),
            Op::Del => {
                let _ = src.next();
            }
            Op::Add => out.push(mine),
        }
    }
    debug_assert_eq!(out.len(), b.len());
    *authors = out;
}

// ---------- 编解码（RLE） ----------

fn encode_runs(authors: &[LineAuthor], hash: u64) -> Value {
    let mut runs: Vec<(Option<Uuid>, Option<i64>, usize)> = Vec::new();
    for a in authors {
        match runs.last_mut() {
            Some(last) if last.0 == a.user && last.1 == a.at => last.2 += 1,
            _ => runs.push((a.user, a.at, 1)),
        }
    }
    let runs: Vec<Value> = runs.into_iter().map(|(u, t, n)| json!({ "u": u.map(|v| v.to_string()), "t": t, "n": n })).collect();
    json!({ "v": FORMAT_VERSION, "hash": format!("{hash:016x}"), "runs": runs })
}

/// 解码。任何一处不合法都返回 `None`（调用方退化成「未标注」，不会拿到半份脏数据）。
fn decode(v: &Value) -> Option<(u64, Vec<LineAuthor>)> {
    if v.get("v")?.as_i64()? != FORMAT_VERSION {
        return None;
    }
    let hash = u64::from_str_radix(v.get("hash")?.as_str()?, 16).ok()?;
    let runs = v.get("runs")?.as_array()?;
    let mut out: Vec<LineAuthor> = Vec::new();
    for r in runs {
        let user = match r.get("u") {
            None | Some(Value::Null) => None,
            Some(s) => Some(Uuid::parse_str(s.as_str()?).ok()?),
        };
        let at = r.get("t").and_then(|t| t.as_i64());
        let n = r.get("n")?.as_u64()? as usize;
        if n == 0 || n > MAX_RUN_LINES {
            return None;
        }
        out.extend(std::iter::repeat_n(LineAuthor { user, at }, n));
    }
    Some((hash, out))
}

/// 快照时用：把 `wiki_crdt.line_authors` 抄进版本行。
///
/// 只在**指纹与这一版正文一致**时才抄 —— 对不上说明两边不同步，
/// 抄过去就是错标，宁可整版「未标注」。
pub fn carry_over(stored: Option<&Value>, text: &str) -> Option<Value> {
    let hash = text_hash(text);
    let (h, rows) = decode(stored?)?;
    if h != hash || rows.len() != line_count(text) {
        return None;
    }
    Some(encode_runs(&rows, hash))
}

/// 这份 RLE 里出现过的用户 id（去重）。给「批量查显示名」用 ——
/// 前端拉不到用户列表（`users::service::list_users` 第一行就是 `require_admin`），
/// 所以「id → 人名」只能后端解析好一起发过去。
/// 解不出来（格式不对）就当没有 —— 与读取侧「退化成未标注」同一口径。
pub fn author_ids(stored: &Value) -> Vec<Uuid> {
    let Some((_, rows)) = decode(stored) else {
        return Vec::new();
    };
    let mut out: Vec<Uuid> = rows.into_iter().filter_map(|a| a.user).collect();
    out.sort();
    out.dedup();
    out
}

/// 整篇归一个人的状态。用于「新建文档」——正文就是创建者填的，别写成「未标注」。
pub fn attributed_to(text: &str, user: Uuid, at: i64) -> Value {
    let authors = vec![LineAuthor { user: Some(user), at: Some(at) }; line_count(text)];
    encode_runs(&authors, text_hash(text))
}

/// 一份文档在内存里的逐行作者状态。与 `Doc` 一起放在 `SessionRegistry` 的条目里。
#[derive(Debug, Clone)]
pub struct Tracker {
    authors: Vec<LineAuthor>,
    /// 被跟踪文本的指纹。每次 `apply` 都校验；对不上说明两边不同步。
    hash: u64,
}

impl Tracker {
    /// 按当前文本造一份「全部未标注」的状态。
    #[cfg(test)]
    pub fn from_text(text: &str) -> Self {
        Self {
            authors: vec![LineAuthor::default(); line_count(text)],
            hash: text_hash(text),
        }
    }

    /// 从库里存的那份恢复；**指纹与当前文本对得上才用**，否则整份降级成「未标注」。
    pub fn from_stored(stored: Option<&Value>, text: &str) -> Self {
        let hash = text_hash(text);
        let authors = stored
            .and_then(decode)
            .filter(|(h, rows)| *h == hash && rows.len() == line_count(text))
            .map(|(_, rows)| rows)
            .unwrap_or_else(|| vec![LineAuthor::default(); line_count(text)]);
        Self { authors, hash }
    }

    /// 记一次改动。`before` 必须与当前跟踪的文本一致。
    pub fn apply(&mut self, before: &str, after: &str, user: Uuid, at: i64) {
        if text_hash(before) != self.hash {
            // 与库里那份不同步（服务重启后没恢复上、或中间有人走了 REST 保存）。
            // 先整份降级成「未标注」，再按本次差异把**新增**行标给这个人 ——
            // 新增行归他是准的（这次 update 就是他产生的），存量行宁可不标。
            self.authors = vec![LineAuthor::default(); line_count(before)];
        }
        apply_edit(&mut self.authors, before, after, user, at);
        self.hash = text_hash(after);
    }

    pub fn to_json(&self) -> Value {
        encode_runs(&self.authors, self.hash)
    }

    /// 生产路径取行作者：`[from_line, to_line]`（0 起、含端点，越界自动收敛）内出现过的
    /// **去重**作者 id（按首次出现的顺序）。空文档 / 区间内全未标注 ⇒ 空。
    /// 主要消费方：批注通知「这一行的作者」（`wiki::annotations`）。
    pub fn author_ids_in_lines(&self, from_line: usize, to_line: usize) -> Vec<Uuid> {
        let Some(last) = self.authors.len().checked_sub(1) else {
            return Vec::new();
        };
        let from = from_line.min(last);
        let to = to_line.min(last);
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for a in &self.authors[from..=to] {
            if let Some(u) = a.user {
                if seen.insert(u) {
                    out.push(u);
                }
            }
        }
        out
    }

    /// 仅供测试 / 断言用。
    #[cfg(test)]
    pub fn authors(&self) -> &[LineAuthor] {
        &self.authors
    }

    /// 仅供测试 / 断言用。
    #[cfg(test)]
    pub fn hash(&self) -> u64 {
        self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    fn known(authors: &[LineAuthor], line: usize) -> Option<Uuid> {
        authors[line].user
    }

    // ---- 切分必须与前端 splitLines 同口径 ----

    #[test]
    fn split_matches_frontend_semantics() {
        assert_eq!(line_count(""), 0);
        assert_eq!(line_count("a"), 1);
        assert_eq!(line_count("a\n"), 1, "末尾那个换行不算多一行");
        assert_eq!(line_count("a\nb"), 2);
        assert_eq!(line_count("a\n\n"), 2, "a 后面一个空行");
        assert_eq!(line_count("\n"), 1);
        assert_eq!(line_count("a\r\nb"), 2, "CRLF 要归一");
        assert_eq!(line_count("a\rb"), 2, "裸 CR 也要归一");
    }

    // ---- apply_edit 基本行为 ----

    #[test]
    fn insert_in_middle_only_marks_the_new_line() {
        let mut authors = vec![LineAuthor { user: Some(u(1)), at: Some(100) }, LineAuthor { user: Some(u(1)), at: Some(100) }];
        apply_edit(&mut authors, "a\nb", "a\nNEW\nb", u(2), 200);
        assert_eq!(authors.len(), 3);
        assert_eq!(known(&authors, 0), Some(u(1)));
        assert_eq!(known(&authors, 1), Some(u(2)), "插入的那行归插入者");
        assert_eq!(known(&authors, 2), Some(u(1)));
    }

    #[test]
    fn delete_drops_the_author_with_the_line() {
        let mut authors = vec![
            LineAuthor { user: Some(u(1)), at: Some(100) },
            LineAuthor { user: Some(u(2)), at: Some(150) },
            LineAuthor { user: Some(u(1)), at: Some(100) },
        ];
        apply_edit(&mut authors, "a\nb\nc", "a\nc", u(3), 300);
        assert_eq!(authors.len(), 2);
        assert_eq!(known(&authors, 0), Some(u(1)));
        assert_eq!(known(&authors, 1), Some(u(1)), "c 行的作者跟着 c 走");
    }

    #[test]
    fn editing_a_line_moves_it_to_the_editor() {
        let mut authors = vec![LineAuthor { user: Some(u(1)), at: Some(100) }, LineAuthor { user: Some(u(1)), at: Some(100) }];
        apply_edit(&mut authors, "a\nb", "a\nb2", u(2), 200);
        assert_eq!(authors.len(), 2);
        assert_eq!(known(&authors, 0), Some(u(1)));
        assert_eq!(known(&authors, 1), Some(u(2)), "改过的行归改动者");
    }

    #[test]
    fn misaligned_input_is_discarded_not_misattributed() {
        // 3 个作者对 2 行 —— 对不上就该整份作废，而不是猜
        let mut authors = vec![LineAuthor { user: Some(u(1)), at: Some(100) }; 3];
        apply_edit(&mut authors, "a\nb", "a\nb\nc", u(2), 200);
        assert_eq!(authors.len(), 3);
        assert!(authors.iter().all(|a| a.user.is_none()), "对不上时全部未标注");
    }

    #[test]
    fn empty_document_round_trip() {
        let mut authors = Vec::new();
        apply_edit(&mut authors, "", "hello", u(1), 10);
        assert_eq!(authors.len(), 1);
        assert_eq!(known(&authors, 0), Some(u(1)));
        apply_edit(&mut authors, "hello", "", u(1), 11);
        assert!(authors.is_empty());
    }

    // ---- Tracker：指纹校验与降级 ----

    #[test]
    fn tracker_keeps_authors_across_edits() {
        let mut t = Tracker::from_text("a\nb\nc");
        t.apply("a\nb\nc", "a\nB\nc", u(1), 100);
        assert_eq!(known(t.authors(), 1), Some(u(1)));
        t.apply("a\nB\nc", "a\nB\nc\nd", u(2), 200);
        assert_eq!(known(t.authors(), 1), Some(u(1)), "老行的作者不受影响");
        assert_eq!(known(t.authors(), 3), Some(u(2)));
        assert_eq!(t.hash(), text_hash("a\nB\nc\nd"));
    }

    #[test]
    fn tracker_resets_when_text_does_not_match_but_still_marks_new_lines() {
        let mut t = Tracker::from_text("a\nb");
        // 传进来的 before 和跟踪的文本不是一回事 ⇒ 存量行降级，但新增行仍归本次改动者
        t.apply("x\ny\nz", "x\ny\nz\nNEW", u(7), 300);
        assert_eq!(t.authors().len(), 4);
        assert!(t.authors()[0].user.is_none(), "存量行不猜");
        assert_eq!(known(t.authors(), 3), Some(u(7)), "新增行是准的");
    }

    #[test]
    fn from_stored_rejects_a_hash_mismatch() {
        let stored = {
            let t = {
                let mut t = Tracker::from_text("a\nb");
                t.apply("a\nb", "a\nB", u(1), 5);
                t
            };
            t.to_json()
        };
        // 同一份文本 ⇒ 用得上
        let ok = Tracker::from_stored(Some(&stored), "a\nB");
        assert_eq!(known(ok.authors(), 1), Some(u(1)));
        // 文本变了 ⇒ 整份降级，不能拿着旧标注去对新的行
        let stale = Tracker::from_stored(Some(&stored), "a\nB\nc");
        assert_eq!(stale.authors().len(), 3);
        assert!(stale.authors().iter().all(|a| a.user.is_none()));
    }

    // ---- author_ids_in_lines：批注通知「这一行的作者」----

    #[test]
    fn author_ids_in_lines_collects_distinct_users_in_range() {
        let mut t = Tracker::from_text("a\nb\nc\nd");
        t.apply("a\nb\nc\nd", "a\nB\nc\nD", u(7), 1); // 第 2、4 行归 u(7)，其余未标注
        assert_eq!(t.author_ids_in_lines(1, 1), vec![u(7)], "框中 b 行");
        assert_eq!(t.author_ids_in_lines(0, 1), vec![u(7)], "未标注行跳过");
        assert_eq!(t.author_ids_in_lines(0, 3), vec![u(7)], "同一人多行去重");
        assert_eq!(t.author_ids_in_lines(2, 999), vec![u(7)], "越界收敛");
        assert_eq!(t.author_ids_in_lines(3, 0), vec![u(7)], "from > to 也能用");
        // 多个人按首次出现排序
        let mut t2 = Tracker::from_text("x\ny");
        t2.apply("x\ny", "X\ny", u(1), 1);
        t2.apply("X\ny", "X\nY", u(2), 2);
        assert_eq!(t2.author_ids_in_lines(0, 1), vec![u(1), u(2)]);
        // 全未标注 / 空文档 ⇒ 空
        let cold = Tracker::from_text("x\ny");
        assert!(cold.author_ids_in_lines(0, 1).is_empty());
        let empty = Tracker::from_text("");
        assert!(empty.author_ids_in_lines(0, 0).is_empty());
    }

    // ---- RLE 往返 ----

    #[test]
    fn rle_round_trip_and_compaction() {
        let mut authors = Vec::new();
        apply_edit(&mut authors, "", "a\nb\nc\nd", u(1), 10);
        apply_edit(&mut authors, "a\nb\nc\nd", "a\nB\nc\nd", u(2), 20);
        let json = encode_runs(&authors, 0xdead_beef);
        let runs = json["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 3, "a / B / c+d 三段：连续同作者要压成一个 run");
        assert_eq!(runs[2]["n"], 2);
        assert_eq!(json["hash"], "00000000deadbeef");

        let (h, back) = decode(&json).unwrap();
        assert_eq!(h, 0xdead_beef);
        assert_eq!(back, authors);
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode(&json!({})).is_none());
        assert!(decode(&json!({"v": 999, "hash": "00", "runs": []})).is_none(), "格式版本不认识");
        assert!(decode(&json!({"v": 1, "hash": "00", "runs": [{"u": null, "t": null, "n": 0}]})).is_none(), "n=0 不合法");
        assert!(decode(&json!({"v": 1, "hash": "zz", "runs": []})).is_none(), "hash 不是十六进制");
        assert!(decode(&json!({"v": 1, "hash": "00", "runs": [{"u": "不是 uuid", "t": null, "n": 1}]})).is_none());
    }

    // ---- author_ids：给「批量查显示名」收集要查哪些人 ----

    #[test]
    fn author_ids_collects_distinct_users_only() {
        let stored = {
            let mut t = Tracker::from_text("a\nb\nc\nd");
            t.apply("a\nb\nc\nd", "a\nB\nc\nD", u(7), 1); // 第 2、4 行归 u(7)，其余仍是未标注
            t.to_json()
        };
        assert_eq!(author_ids(&stored), vec![u(7)]);

        // 多个人 + 未标注混在一起：只取真人，且去重
        let authors = vec![
            LineAuthor { user: Some(u(1)), at: Some(1) },
            LineAuthor::default(),
            LineAuthor { user: Some(u(2)), at: Some(2) },
            LineAuthor { user: Some(u(1)), at: Some(3) },
        ];
        assert_eq!(author_ids(&encode_runs(&authors, 0)), vec![u(1), u(2)]);

        // 全是未标注 ⇒ 一个都不用查
        let none = encode_runs(&[LineAuthor::default(), LineAuthor::default()], 0);
        assert!(author_ids(&none).is_empty());

        // 解不出来（格式坏了）⇒ 当成「没有人」，而不是 panic / 半份脏数据
        assert!(author_ids(&json!({"v": 999})).is_empty());
        assert!(author_ids(&json!({})).is_empty());
    }

    // ---- carry_over：抄进版本行前必须校验 ----

    #[test]
    fn carry_over_only_when_text_matches() {
        let stored = {
            let mut t = Tracker::from_text("a\nb");
            t.apply("a\nb", "a\nB", u(1), 5);
            t.to_json()
        };
        assert!(carry_over(Some(&stored), "a\nB").is_some());
        assert!(carry_over(Some(&stored), "a\nB\nc").is_none(), "行数对不上不抄");
        assert!(carry_over(Some(&stored), "a\nX").is_none(), "内容对不上不抄");
        assert!(carry_over(None, "a\nB").is_none());
    }

    // ---- 独立交叉验证：与一个「朴素逐行状态机」比对 ----

    /// 朴素实现：不用 LCS，只按「公共前缀 + 公共后缀」定位改动区间，把区间内**所有**
    /// 新行都记成本次编辑者。
    ///
    /// ⚠️ 它只在「改动区间内**两侧没有公共行**」时才和 LCS 版本等价 ——
    /// 比如 `a/b/c/d/e → a/B/c/D/e`，中间的 `c` 没变，LCS 认得出（保留原作者），
    /// 朴素版却把它当新行。所以喂给它的样例必须满足这个前提（见下面的用例）。
    fn naive_apply(authors: &mut Vec<LineAuthor>, before: &str, after: &str, user: Uuid, at: i64) {
        let nb = normalize(before);
        let na = normalize(after);
        let a = split_refs(&nb);
        let b = split_refs(&na);
        assert_eq!(authors.len(), a.len());

        let mut head = 0;
        while head < a.len() && head < b.len() && a[head] == b[head] {
            head += 1;
        }
        let mut ta = a.len();
        let mut tb = b.len();
        while ta > head && tb > head && a[ta - 1] == b[tb - 1] {
            ta -= 1;
            tb -= 1;
        }

        let mut out: Vec<LineAuthor> = authors[..head].to_vec();
        out.extend(std::iter::repeat_n(LineAuthor { user: Some(user), at: Some(at) }, tb - head));
        out.extend_from_slice(&authors[ta..]);
        *authors = out;
    }

    #[test]
    fn cross_check_against_naive_implementation() {
        // ⚠️ 每个用例都必须满足 `naive_apply` 的前提：改动区间内两侧没有公共行。
        let docs: &[(&str, &str)] = &[
            ("a\nb\nc", "a\nb\nc"),
            ("a\nb\nc", "a\nNEW\nb\nc"),
            ("a\nb\nc", "a\nc"),
            ("a\nb\nc", "a\nb\nc\nd"),
            ("# 标题\n\n正文一\n正文二", "# 标题\n\n正文一改了\n正文二"),
            ("one", "one\ntwo\nthree"),
            ("one\ntwo\nthree", "one"),
            ("", "只有一行"),
            ("只有一行", ""),
            ("a\nb\nc\nd\ne", "a\nB\nC\nD\ne"),
        ];
        for (before, after) in docs {
            let n = line_count(before);
            let mut lhs: Vec<LineAuthor> = (0..n)
                .map(|i| LineAuthor {
                    user: Some(u(i as u8)),
                    at: Some(i as i64),
                })
                .collect();
            let mut rhs = lhs.clone();
            apply_edit(&mut lhs, before, after, u(200), 999);
            naive_apply(&mut rhs, before, after, u(200), 999);
            assert_eq!(lhs, rhs, "与朴素实现不一致: {before:?} -> {after:?}");
        }
    }

    /// 改动区间里**没变的行**必须保留原作者 —— 这是 LCS 版比朴素版强的地方，
    /// 也是前端 `text-diff.ts::diffLines` 的口径（同样是「前缀/后缀裁剪 + LCS」）。
    /// 若这里退化成「整段中间都算新行」，界面上会显示「c 这行也被改了」，与 diff 视图自相矛盾。
    #[test]
    fn unchanged_line_inside_the_edit_keeps_its_author() {
        let before = "a\nb\nc\nd\ne";
        let mut authors: Vec<LineAuthor> = (0..5)
            .map(|i| LineAuthor {
                user: Some(u(i as u8)),
                at: Some(i as i64),
            })
            .collect();
        apply_edit(&mut authors, before, "a\nB\nc\nD\ne", u(200), 999);

        assert_eq!(known(&authors, 0), Some(u(0)), "第一行没动");
        assert_eq!(known(&authors, 1), Some(u(200)), "b 被改成 B");
        assert_eq!(known(&authors, 2), Some(u(2)), "c 没动，必须还是原来那个人");
        assert_eq!(known(&authors, 3), Some(u(200)), "d 被改成 D");
        assert_eq!(known(&authors, 4), Some(u(4)), "最后一行没动");
    }

    /// 不变式：任何一次 apply 之后，行数都必须与 after 的行数相等。
    #[test]
    fn invariant_line_count_always_matches() {
        let cases: &[(&str, &str)] = &[("", "a"), ("a", ""), ("a\n\n\n", "a\n"), ("\n\n", "\n\n\n"), ("x\ny", "y\nx"), ("dup\ndup\ndup", "dup\ndup")];
        for (before, after) in cases {
            let mut t = Tracker::from_text(before);
            t.apply(before, after, u(3), 1);
            assert_eq!(t.authors().len(), line_count(after), "{before:?} -> {after:?}");
        }
    }
}
