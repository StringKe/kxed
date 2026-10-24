//! SQLx 的 MySQL ping 与预处理在等回包时被取消，不登记待读的回包：连接回池后每条语句读到上一条的回复，
//! `BEGIN` 读到不带事务标志的 OK 报 `BeginFailed`，查询拿到别的语句的结果。归还检查发现回包错位时丢弃这条连接。

use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait};
use std::future::Future;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 请求已送达服务端、回包仍扣在代理里时放弃请求。
const ABANDON_AFTER: Duration = Duration::from_millis(300);
const CONNECTION_ID: &str = "SELECT CAST(CONNECTION_ID() AS SIGNED)";

/// 夹在连接池与数据库之间的 TCP 代理：冻结时请求照常送达，回包留在代理里，解冻后原样送出。
struct Proxy {
    url: String,
    frozen: watch::Sender<bool>,
    accept: JoinHandle<()>,
}

impl Proxy {
    async fn start(url: &str) -> Self {
        let mut url = url::Url::parse(url).unwrap();
        let upstream = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap_or(3306));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        url.set_host(Some("127.0.0.1")).unwrap();
        url.set_port(Some(listener.local_addr().unwrap().port()))
            .unwrap();
        let (frozen, _) = watch::channel(false);
        let pipes = frozen.clone();
        let accept = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(&upstream).await.unwrap();
                tokio::spawn(pipe(client, server, pipes.subscribe()));
            }
        });
        Self {
            url: url.into(),
            frozen,
            accept,
        }
    }

    fn freeze(&self) {
        self.frozen.send_replace(true);
    }

    fn thaw(&self) {
        self.frozen.send_replace(false);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn pipe(client: TcpStream, server: TcpStream, mut frozen: watch::Receiver<bool>) {
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_server, mut to_server) = server.into_split();
    let upload = tokio::io::copy(&mut from_client, &mut to_server);
    let download = async {
        let mut buffer = vec![0_u8; 16 * 1024];
        while let Ok(read @ 1..) = from_server.read(&mut buffer).await {
            let _ = frozen.wait_for(|frozen| !frozen).await;
            if to_client.write_all(&buffer[..read]).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        _ = upload => {}
        _ = download => {}
    }
}

async fn scalar(pool: &DatabaseConnection, sql: &str) -> i64 {
    let statement = Statement::from_string(DbBackend::MySql, sql);
    let row = pool.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

/// 归还在后台任务里完成：等池里没有正在归还的连接，再冻结或取下一条连接。
async fn settled(pool: &DatabaseConnection) {
    let pool = pool.get_mysql_connection_pool();
    tokio::time::timeout(EVENT_LIMIT, async {
        while pool.size() != u32::try_from(pool.num_idle()).unwrap() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the released connection never settled within EVENT_LIMIT");
}

/// 回包被扣住时取消 `cancelled` 发出的请求，解冻后同一个池上的事务与查询都读到自己的回复，错位的那条连接已被丢弃。
async fn cancel_then_reuse<F: Future>(cancelled: impl FnOnce(DatabaseConnection) -> F) {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the MySQL or TiDB test database");
    assert!(
        url.starts_with("mysql:"),
        "only MySQL protocol connections lose track of cancelled replies; services rounds leaves this case out of the pg round"
    );
    let _slot = crate::support::DATABASE_SLOTS.acquire().await.unwrap();
    let proxy = Proxy::start(&url).await;
    let config = SqlTaskStoreConfig {
        url: proxy.url.clone().into(),
        max_connections: 1,
        ..Default::default()
    };
    let pool = SqlTaskStore::__connect_pool(&config, |options| {
        options.min_connections(0);
    })
    .await
    .unwrap();
    // 会话默认 5 秒空闲断开；服务端断开后重建的连接会掩盖错位。
    pool.execute_unprepared("SET SESSION wait_timeout = 3600")
        .await
        .unwrap();
    let before = scalar(&pool, CONNECTION_ID).await;
    settled(&pool).await;
    proxy.freeze();
    let request = tokio::time::timeout(ABANDON_AFTER, cancelled(pool.clone())).await;
    assert!(
        request.is_err(),
        "the request must still wait for its withheld reply"
    );
    proxy.thaw();
    settled(&pool).await;
    let transaction = pool.begin().await.expect("BEGIN reads its own reply");
    transaction.rollback().await.unwrap();
    assert_eq!(scalar(&pool, "SELECT CAST(42 AS SIGNED)").await, 42);
    assert_ne!(
        scalar(&pool, CONNECTION_ID).await,
        before,
        "the out-of-sync connection must not return to the pool"
    );
    pool.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL or TiDB)"]
async fn mysql_a_cancelled_ping_does_not_shift_later_replies() {
    cancel_then_reuse(|pool| async move { pool.ping().await }).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL or TiDB)"]
async fn mysql_a_cancelled_prepare_does_not_shift_later_replies() {
    cancel_then_reuse(|pool| async move {
        let sql = "SELECT CAST(? AS SIGNED) AS prepared_once";
        let statement = Statement::from_sql_and_values(DbBackend::MySql, sql, [7_i64.into()]);
        pool.query_one_raw(statement).await
    })
    .await;
}
