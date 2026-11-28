use crate::server::FakeRedis;
use crate::{eventually, manager, POOL_SIZE};
use kxed_plugins::redis::fred::interfaces::KeysInterface;
use kxed_plugins::redis::RedisPool;

/// 网络黑洞后立即停机：连接仍显示已连接，QUIT 排在收不到回复的在途命令之后发不出去。
/// shutdown 在自己的切片内强制关闭连接即算完成，不报超时；在途命令的调用方拿到错误，不会一直挂起。
async fn shutdown_right_after_a_blackhole(command_timeout: &str) {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.command_timeout", command_timeout),
            ("redis.health_check_interval", "60s"),
        ],
    );
    manager.boot().await.unwrap();
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    server.go_silent();
    let in_flight = pool
        .clients()
        .iter()
        .cloned()
        .map(|client| tokio::spawn(async move { client.get::<Option<String>, _>("key").await }))
        .collect::<Vec<_>>();
    eventually(
        "every pool connection to carry an unanswered command",
        || server.gets_read() >= POOL_SIZE as usize,
    )
    .await;

    manager
        .shutdown()
        .await
        .unwrap_or_else(|error| panic!("command_timeout {command_timeout}: {error}"));
    for call in in_flight {
        assert!(call.await.unwrap().is_err());
    }
    eventually("shutdown to close every connection", || {
        server.open_connections() == 0
    })
    .await;
}

/// 命令超时长于停机切片：QUIT 由 plugin 的切片截断。
#[tokio::test]
async fn shutdown_right_after_a_blackhole_succeeds_when_the_budget_runs_out_first() {
    shutdown_right_after_a_blackhole("60s").await;
}

/// 命令超时短于停机切片：Fred 自己的 QUIT 超时先到，unresponsive 检查同时在断开连接。
#[tokio::test]
async fn shutdown_right_after_a_blackhole_succeeds_when_the_quit_times_out_first() {
    shutdown_right_after_a_blackhole("300ms").await;
}
