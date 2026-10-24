//! 探测连接借出后 ping 在等回包时被取消：MySQL 上 SQLx 不登记待读的回包，只 ping 的归还检查读到这份迟到的 OK 就放行，
//! 之后探测连接上的每条语句读到上一条的回复。归还检查发现回包错位时关闭这条连接，下一次复查读到自己的回复。

use crate::SqlAuthStore;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 请求已送达服务端、回包仍扣在代理里时放弃请求；短于探测连接的归还期限，解冻后归还检查照常读到回包。
const ABANDON_AFTER: Duration = Duration::from_millis(300);

/// 夹在连接池与数据库之间的 TCP 代理：冻结时请求照常送达，回包留在代理里，解冻后原样送出。
struct Proxy {
    url: String,
    frozen: watch::Sender<bool>,
    accept: JoinHandle<()>,
}

impl Proxy {
    async fn start(url: &str) -> Self {
        let scheme_end = url.find("://").expect("database URL must contain ://") + 3;
        let rest = &url[scheme_end..];
        let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let host_start = rest[..authority_end].rfind('@').map_or(0, |at| at + 1);
        let host = &rest[host_start..authority_end];
        let upstream = match (host.contains(':'), url.starts_with("mysql:")) {
            (true, _) => host.to_owned(),
            (false, true) => format!("{host}:3306"),
            (false, false) => format!("{host}:5432"),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (frozen, _) = watch::channel(false);
        let pipes = frozen.clone();
        let accept = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(&upstream).await.unwrap();
                tokio::spawn(pipe(client, server, pipes.subscribe()));
            }
        });
        Self {
            url: format!(
                "{}127.0.0.1:{port}{}",
                &url[..scheme_end + host_start],
                &rest[authority_end..]
            ),
            frozen,
            accept,
        }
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

async fn number(db: &DatabaseConnection, value: i64) -> i64 {
    let backend = db.get_database_backend();
    let integer = match backend {
        DbBackend::Postgres => "BIGINT",
        _ => "SIGNED",
    };
    let sql = format!("SELECT CAST({value} AS {integer})");
    let row = db
        .query_one_raw(Statement::from_string(backend, sql))
        .await
        .unwrap()
        .expect("the statement reads its own result row");
    row.try_get_by_index::<i64>(0).unwrap()
}

/// 借出探测连接后冻结，取消它的 ping 再交还；交还在后台任务里完成，等池里没有正在归还的连接再继续。
async fn abandon_ping<DB: sea_orm::sqlx::Database>(pool: &sea_orm::sqlx::Pool<DB>, proxy: &Proxy) {
    use sea_orm::sqlx::Connection;
    let settled = || async {
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while pool.size() as usize != pool.num_idle() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the released probe connection never settled within EVENT_LIMIT");
    };
    settled().await;
    let mut connection = pool.acquire().await.unwrap();
    proxy.frozen.send_replace(true);
    let ping = tokio::time::timeout(ABANDON_AFTER, connection.ping()).await;
    assert!(
        ping.is_err(),
        "the ping must still wait for its withheld reply"
    );
    drop(connection);
    proxy.frozen.send_replace(false);
    settled().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_cancelled_ping_on_the_probe_connection_does_not_shift_later_replies() {
    let url =
        std::env::var("KXED_TEST_AUTH_DATABASE_URL").expect("set KXED_TEST_AUTH_DATABASE_URL");
    let proxy = Proxy::start(&url).await;
    let mut options = ConnectOptions::new(proxy.url.clone());
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let store = SqlAuthStore::new(database.clone(), "probe-replies")
        .await
        .unwrap();
    let probe = store
        .probe_connection()
        .expect("SQL stores keep a probe connection")
        .clone();
    assert_eq!(number(&probe, 1).await, 1);
    match probe.get_database_backend() {
        #[cfg(feature = "storage-postgres")]
        DbBackend::Postgres => abandon_ping(probe.get_postgres_connection_pool(), &proxy).await,
        #[cfg(feature = "storage-mysql")]
        DbBackend::MySql => abandon_ping(probe.get_mysql_connection_pool(), &proxy).await,
        backend => panic!("unsupported backend {backend:?}"),
    }
    assert_eq!(number(&probe, 42).await, 42);
    assert_eq!(number(&probe, 43).await, 43);
    probe.close().await.unwrap();
    database.close().await.unwrap();
}
