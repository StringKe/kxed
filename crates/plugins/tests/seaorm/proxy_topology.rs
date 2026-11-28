//! `database.url` 经按连接轮转的 TCP 代理分发到两台 MySQL：`new()` 只比库名，照常启动；`from_connection` 比 `@@server_uuid`，交进来的池与复查池落在不同节点时以 `are not the same database` 启动失败。
//! Task 的 `.within` 与 auth、Fly 的 `delete_user_within` 都用 `kxed_core::database::same_table` 比对事务落到的节点，`new()` 启动的应用在这类代理后会按事务落点随机拒绝。
#![cfg(feature = "seaorm-mysql")]

use kxed_core::database::{same_table, table_identity};
use kxed_core::testing::PluginHarness;
use kxed_plugins::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DatabaseTransaction,
    TransactionTrait,
};
use kxed_plugins::seaorm::SeaOrmPlugin;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

/// 两台 MySQL 冷启动并完成初始化的上限。
const MYSQL_START: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(500);
const ATTEMPTS: usize = 6;
const MISMATCH: &str = "are not the same database";
/// 表名只参与 TiDB 的身份查询，MySQL 上不要求它存在。
const TABLE: &str = "kxed_proxy_probe";

/// 一台专用 MySQL：取轮次库容器的镜像，固定发布到本机一个空闲端口，结束时连同数据卷删除。
struct Server {
    name: String,
    port: u16,
}

impl Server {
    fn start(image: &str, label: &str) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let server = Self {
            name: format!("kxed-seaorm-proxy-{label}-{}", std::process::id()),
            port,
        };
        server.remove();
        let publish = format!("127.0.0.1:{port}:3306");
        docker(&[
            "run",
            "--detach",
            "--name",
            &server.name,
            "--publish",
            &publish,
            "--env",
            "MYSQL_ROOT_PASSWORD=kxed",
            "--env",
            "MYSQL_DATABASE=kxed_app",
            image,
        ]);
        server
    }

    fn remove(&self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.name])
            .output();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.remove();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {}: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn url(port: u16) -> String {
    format!("mysql://root:kxed@127.0.0.1:{port}/kxed_app")
}

async fn ready(port: u16) {
    let ready = tokio::time::timeout(MYSQL_START, async {
        loop {
            if let Ok(db) = Database::connect(url(port)).await {
                let answered = db.execute_unprepared("SELECT 1").await.is_ok();
                let _ = db.close().await;
                if answered {
                    return;
                }
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    ready.unwrap_or_else(|_| panic!("MySQL on port {port} never accepted statements"));
}

/// 每个新连接轮流转给下一台，连接内的字节原样双向搬运。
async fn round_robin(upstreams: [u16; 2]) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let next = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let (mut client, _) = listener.accept().await.unwrap();
            let upstream = upstreams[next.fetch_add(1, Ordering::Relaxed) % 2];
            tokio::spawn(async move {
                let mut server = TcpStream::connect(("127.0.0.1", upstream)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
            });
        }
    });
    port
}

fn harness(proxy: &str, plugin: SeaOrmPlugin) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", proxy)
        .config_override("database.max_connections", 4)
        .plugin(plugin)
}

/// 同时持有 4 个事务，池为它们新建的连接轮流落在两台上，各自与启动时记下的身份比对。
async fn transactions_match(db: &DatabaseConnection, expected: Option<&str>) -> Vec<bool> {
    let mut held: Vec<DatabaseTransaction> = Vec::new();
    for _ in 0..4 {
        held.push(db.begin().await.unwrap());
    }
    let mut matched = Vec::new();
    for transaction in &held {
        matched.push(same_table(transaction, TABLE, expected).await.unwrap());
    }
    for transaction in held {
        transaction.rollback().await.unwrap();
    }
    matched
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_TASK_DATABASE_CONTAINER naming a MySQL container and docker"]
async fn a_round_robin_proxy_over_two_mysql_servers() {
    let shared = std::env::var("KXED_TEST_TASK_DATABASE_CONTAINER")
        .expect("set KXED_TEST_TASK_DATABASE_CONTAINER");
    let image = docker(&["inspect", "--format", "{{.Config.Image}}", &shared]);
    assert!(
        image.contains("mysql"),
        "the round's database container must run MySQL: {image}"
    );
    let servers = [Server::start(&image, "a"), Server::start(&image, "b")];
    for server in &servers {
        ready(server.port).await;
    }
    let proxy = url(round_robin([servers[0].port, servers[1].port]).await);

    let mut rejected = 0;
    for attempt in 0..ATTEMPTS {
        let mut running = harness(&proxy, SeaOrmPlugin::new())
            .boot()
            .await
            .unwrap_or_else(|error| panic!("new() boot {attempt}: {error}"));
        let db = running.require_state::<DatabaseConnection>().unwrap();
        let expected = table_identity(&*db, TABLE).await.unwrap();
        let matched = transactions_match(&db, expected.as_deref()).await;
        assert!(
            matched.contains(&true) && matched.contains(&false),
            "attempt {attempt}: {matched:?}"
        );
        rejected += matched.iter().filter(|same| !**same).count();
        running.shutdown().await.unwrap();
    }
    println!(
        "new(): {ATTEMPTS} boots, {rejected} of {} transactions landed on the other server",
        ATTEMPTS * 4
    );

    let mut mismatched = 0;
    for attempt in 0..ATTEMPTS {
        let mut options = ConnectOptions::new(proxy.clone());
        options.max_connections(1).min_connections(1);
        let pool = Database::connect(options).await.unwrap();
        match harness(&proxy, SeaOrmPlugin::from_connection(pool))
            .boot()
            .await
        {
            Ok(mut running) => running.shutdown().await.unwrap(),
            Err(error) => {
                assert!(
                    error.to_string().contains(MISMATCH),
                    "attempt {attempt}: {error}"
                );
                mismatched += 1;
            }
        }
    }
    println!("from_connection: {mismatched} of {ATTEMPTS} boots refused as not the same database");
    assert!(
        mismatched > 0,
        "from_connection never noticed the second server"
    );
}
