//! 优雅停机：收到信号后停止 accept，等在途请求写完再退出。
//!
//! 触发路径是 SIGTERM —— `docker stop`、systemd、容器重建发的都是它。
//! 没有这一层时在途的写请求会被直接切断，客户端看到的是一批 502，而用户正在编辑的
//! 正文可能刚好落在那几条请求上。
//!
//! 但不能无限等：长连接（SSE、大附件下载、慢客户端）不会自己结束，一直等只会拖到
//! Docker 的 SIGKILL（默认 10s 后），反而更容易在事务中间被砍。所以 `GRACE` 之后
//! 由兜底任务强制退出 —— 未提交的写事务由 PostgreSQL 回滚，比被 SIGKILL 更好交代。
//!
//! ⚠️ compose 里的 `stop_grace_period` 必须大于 `GRACE`，否则 SIGKILL 会先到。

use axum::Router;
use std::time::Duration;
use tokio::net::TcpListener;

/// 停机时给在途请求的清空时限。
pub const GRACE: Duration = Duration::from_secs(15);

/// 起服务并等待 `shutdown` 完成。`grace` 只在测试里缩短，生产传 [`GRACE`]。
pub async fn serve_with_shutdown<F>(listener: TcpListener, router: Router, shutdown: F, grace: Duration) -> std::io::Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let (drain_tx, drain_rx) = tokio::sync::watch::channel(false);
    let watchdog = tokio::spawn(force_exit_after_grace(drain_rx, grace));

    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        shutdown.await;
        // 只是「开始排空」的广播，真正等连接清空的是 axum。
        let _ = drain_tx.send(true);
    });

    let result = server.await;
    watchdog.abort();
    result
}

/// 停机兜底：广播开始停机后计时，超过时限仍未退干净就强制退出。
///
/// 正常路径下 axum 先在时限内返回、进程在这个任务被调度前就退出了。
async fn force_exit_after_grace(mut drain: tokio::sync::watch::Receiver<bool>, grace: Duration) {
    if drain.wait_for(|started| *started).await.is_err() {
        return; // 发送端被丢弃 = 从未进入停机流程
    }
    tokio::time::sleep(grace).await;
    // 这里是**故意的**进程级退出（不是某条路径的便捷返回）：
    // 连接一直不关时，除了杀进程没有别的办法让 axum::serve 结束。
    tracing::warn!(grace_seconds = grace.as_secs(), "在途连接未在时限内清空，强制退出");
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use std::sync::Arc;
    use tokio::sync::{Notify, oneshot};

    /// 真起一个 listener + 真连 TCP —— 这几条断言的意义就在于验证 axum 的排空行为，
    /// 用 `Router::oneshot` 是测不到的（那根本不经过连接层）。
    #[tokio::test]
    async fn drains_in_flight_request_before_exiting() {
        let entered = Arc::new(Notify::new());
        let handler_entered = entered.clone();
        let app = Router::new().route(
            "/slow",
            get(move || {
                let entered = handler_entered.clone();
                async move {
                    entered.notify_one();
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    "drained"
                }
            }),
        );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();

        let server = tokio::spawn(serve_with_shutdown(
            listener,
            app,
            async {
                let _ = stop_rx.await;
            },
            GRACE,
        ));

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let request = tokio::spawn({
            let client = client.clone();
            async move { client.get(format!("http://{addr}/slow")).send().await }
        });

        // 等 handler 真的进去了再发停机信号，否则可能连"在途请求"都还没有。
        tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.expect("请求应进入 handler");
        stop_tx.send(()).unwrap();

        let response = request.await.unwrap().expect("在途请求不该被停机切断");
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().await.unwrap(), "drained");

        timeout_server(server).await;

        // listener 已关闭：新连接连不上。
        assert!(client.get(format!("http://{addr}/slow")).send().await.is_err(), "停机后不应再接受新请求");
    }

    async fn timeout_server(server: tokio::task::JoinHandle<std::io::Result<()>>) {
        match tokio::time::timeout(Duration::from_secs(5), server).await {
            Ok(joined) => joined.expect("server task 不应 panic").expect("server 不应报错"),
            Err(_) => panic!("server 未在停机后退出"),
        }
    }
}
