use super::blackhole_server::{Engine, Server};
use sea_orm::{
    ConnectOptions, ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use std::time::Duration;
use tokio::time::Instant;

/// 远大于内核发送缓冲：对端黑洞后写入停在发送缓冲里，连接带着未写出的数据回池。
const WRITE_BYTES: usize = 16 << 20;
const ABANDON_AFTER: Duration = Duration::from_millis(300);
const RELEASED_WITHIN: Duration = Duration::from_secs(3);
/// 维护任务每个 `idle_timeout` 周期检查一次，空闲连接在一到两个周期内被回收；黑洞必须在此之前落地。
const IDLE: Duration = Duration::from_secs(3);
/// 优雅关闭只写出关闭报文；挂起时要等 TCP 重传放弃的数分钟，这个上限足以区分。
const CLOSED_WITHIN: Duration = Duration::from_secs(15);

/// 连接在黑洞前开好事务，黑洞后发出 16MiB 参数写入，`ABANDON_AFTER` 后放弃；`hold` 之后才交还连接。
/// 交还时名额必须在 `RELEASED_WITHIN` 内放出：回池清理只能直接丢弃连接，不能等写缓冲写出或对端回包。
async fn abandoned_write_releases_its_slot(
    tune: impl Fn(&mut ConnectOptions) + Clone,
    hold: Duration,
) {
    let engine = Engine::of_round();
    let server = Server::start(engine);
    let database = server.pool(tune).await;
    let (create, insert) = engine.sink();
    database.execute_unprepared(create).await.unwrap();
    let transaction = database.begin().await.unwrap();
    server.netfilter("-I");
    let payload =
        Statement::from_sql_and_values(engine.backend(), insert, [vec![7_u8; WRITE_BYTES].into()]);
    let write = tokio::time::timeout(ABANDON_AFTER, transaction.execute_raw(payload)).await;
    if let Ok(returned) = &write {
        panic!(
            "the write must still be blocked when abandoned, it returned {:?}",
            returned.as_ref().err()
        );
    }
    tokio::time::sleep(hold).await;
    drop(transaction);
    let abandoned = Instant::now();
    while engine.pool_size(&database) > 0 {
        assert!(
            abandoned.elapsed() < RELEASED_WITHIN,
            "the blackholed connection still holds the only pool slot"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    server.netfilter("-D");
}

/// 回池探测超时后的硬关闭直接丢弃连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn an_abandoned_write_on_a_blackholed_connection_frees_the_pool_slot() {
    Box::pin(abandoned_write_releases_its_slot(|_| {}, Duration::ZERO)).await;
}

/// 超过 `max_lifetime` 的连接在探测之前就被判定关闭，同样直接丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn an_overage_connection_with_an_abandoned_write_frees_the_pool_slot() {
    let lifetime = Duration::from_millis(100);
    Box::pin(abandoned_write_releases_its_slot(
        move |options| {
            options.max_lifetime(lifetime);
        },
        lifetime,
    ))
    .await;
}

/// 用过一次且空闲在池里的唯一连接，返回后服务端已黑洞。
/// MySQL 轮次确认连接启用 TLS，MySQL 与 TiDB 轮次调大会话 `wait_timeout`，防止服务端到期断开令挂起在读上的关闭收到 EOF 返回。
async fn idle_on_a_blackholed_server(
    engine: Engine,
    tune: impl Fn(&mut ConnectOptions) + Clone,
) -> (Server, DatabaseConnection, Instant) {
    let server = Server::start(engine);
    let database = server.pool(tune).await;
    if engine != Engine::Postgres {
        database
            .execute_unprepared("SET SESSION wait_timeout = 3600")
            .await
            .unwrap();
    }
    if engine == Engine::MySql {
        let cipher =
            Statement::from_string(DbBackend::MySql, "SHOW SESSION STATUS LIKE 'Ssl_cipher'");
        let row = database.query_one_raw(cipher).await.unwrap().unwrap();
        let cipher = row.try_get::<String>("", "Value").unwrap();
        assert!(
            !cipher.is_empty(),
            "the MySQL round must reach its server over TLS"
        );
    }
    database.execute_unprepared("SELECT 1").await.unwrap();
    let idle_since = Instant::now();
    server.netfilter("-I");
    assert_eq!(
        engine.pool_size(&database),
        1,
        "the blackhole must land while the connection is still idle in the pool"
    );
    (server, database, idle_since)
}

/// 维护任务回收超过 `idle_timeout` 的空闲连接走优雅关闭；服务端不回包时关闭也必须返回并放出名额。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn an_idle_connection_reaped_on_a_blackholed_server_frees_the_pool_slot() {
    let engine = Engine::of_round();
    let (server, database, idle_since) = Box::pin(idle_on_a_blackholed_server(engine, |options| {
        options.idle_timeout(IDLE);
    }))
    .await;
    assert!(
        idle_since.elapsed() < IDLE,
        "the blackhole must land before the reaper can see the connection as idle"
    );
    let blackholed = Instant::now();
    while engine.pool_size(&database) > 0 {
        assert!(
            blackholed.elapsed() < CLOSED_WITHIN,
            "the idle reaper is still closing the only connection on the blackholed server"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server.netfilter("-D");
}

/// 关闭连接池对每条空闲连接走优雅关闭；服务端不回包时关闭也必须完成。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn closing_a_pool_whose_idle_connection_is_blackholed_completes() {
    let engine = Engine::of_round();
    let (server, database, _) = Box::pin(idle_on_a_blackholed_server(engine, |_| {})).await;
    tokio::time::timeout(CLOSED_WITHIN, database.close())
        .await
        .expect("closing the pool must not wait for the blackholed server")
        .unwrap();
    server.netfilter("-D");
}
