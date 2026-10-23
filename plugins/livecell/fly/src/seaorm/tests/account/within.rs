//! 事务开在另一个库上时 `delete_user_within` 返回 `WrongDatabase`，两个库里的账户都不动：SQLite 的另一个文件、同一服务器上的另一个库，
//! 以及 PostgreSQL 另一个集群上同名、同表 OID 的库。

use super::{drop_tables, fixture, Fixture};
use crate::account::AccountError;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, TransactionTrait};
use std::time::{SystemTime, UNIX_EPOCH};

fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{label}_{}_{nanos}", std::process::id())
}

/// 在 `elsewhere` 的事务里删 `fixture.bob` 被拒，账户表里的 bob 还在；`mirror` 是另一个库里同 id 的 bob。
async fn refused_elsewhere(
    fixture: &Fixture,
    elsewhere: &DatabaseConnection,
    mirror: Option<&Fixture>,
) {
    let txn = elsewhere.begin().await.unwrap();
    let refused = fixture.accounts.delete_user_within(&txn, fixture.bob).await;
    txn.commit().await.unwrap();
    assert_eq!(refused, Err(AccountError::WrongDatabase));
    let kept = fixture.accounts.find_user_id("bob").await.unwrap();
    assert_eq!(kept, Some(fixture.bob));
    if let Some(mirror) = mirror {
        assert_eq!(mirror.bob, fixture.bob);
        let untouched = mirror.accounts.find_user_id("bob").await.unwrap();
        assert_eq!(
            untouched,
            Some(mirror.bob),
            "nothing is deleted in the other database"
        );
    }
}

/// 另一个库里有同名的账户表与同 id 的账户：不比对库就会删掉那一行，而账户表所在库里的账户原样保留。
/// sea-orm 给 SQLite 的缺省池只有一个连接，事务占着它时比对仍要完成，不能再从池里取连接。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_a_transaction_on_another_database_deletes_nothing() {
    let file = |name: &str| std::env::temp_dir().join(format!("kxed-fly-{}.sqlite", unique(name)));
    let (home, other) = (file("accounts"), file("elsewhere"));
    let url = |path: &std::path::Path| format!("sqlite://{}?mode=rwc", path.display());
    let db = Database::connect(url(&home)).await.unwrap();
    let elsewhere = Database::connect(url(&other)).await.unwrap();
    let mirror = fixture(&elsewhere).await;
    let fixture = fixture(&db).await;
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;

    let txn = db.begin().await.unwrap();
    fixture
        .accounts
        .delete_user_within(&txn, fixture.bob)
        .await
        .unwrap();
    txn.commit().await.unwrap();
    assert_eq!(fixture.accounts.find_user_id("bob").await.unwrap(), None);

    db.close().await.unwrap();
    elsewhere.close().await.unwrap();
    std::fs::remove_file(home).unwrap();
    std::fs::remove_file(other).unwrap();
}

/// 同一服务器上的另一个库：先是没有账户表，再按同样迁移建表并建同 id 的账户，两次都拒绝。
pub(in crate::seaorm::tests) async fn another_database_of_the_same_server(
    db: &DatabaseConnection,
    url: &str,
) {
    let fixture = fixture(db).await;
    let name = unique("kxed_fly_within");
    db.execute_unprepared(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let (server, _) = url.rsplit_once('/').expect("the URL names a database");
    let elsewhere = Database::connect(format!("{server}/{name}")).await.unwrap();
    refused_elsewhere(&fixture, &elsewhere, None).await;
    let mirror = super::fixture(&elsewhere).await;
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;

    elsewhere.close().await.unwrap();
    let force = match db.get_database_backend() {
        DbBackend::Postgres => " WITH (FORCE)",
        _ => "",
    };
    db.execute_unprepared(&format!("DROP DATABASE {name}{force}"))
        .await
        .unwrap();
    drop_tables(db).await;
}

/// 两台刚 initdb 的集群按同样顺序建表与账户：库名、`fly_users` 的 OID 与 bob 的 id 都相同，只有 `system_identifier` 不同。
#[cfg(feature = "storage-postgres")]
#[tokio::test]
#[ignore = "需要 KXED_TEST_PG_FAKETIME_IMAGE 指向 `docker compose --profile tools build postgres-faketime` 构建的镜像"]
async fn postgres_a_transaction_on_another_cluster_deletes_nothing() {
    let (home, other) = (
        cluster::Cluster::start().await,
        cluster::Cluster::start().await,
    );
    let db = Database::connect(home.url.as_str()).await.unwrap();
    let elsewhere = Database::connect(other.url.as_str()).await.unwrap();
    let fixture = fixture(&db).await;
    let mirror = super::fixture(&elsewhere).await;
    let (ours, theirs) = (
        cluster::identity(&db, "fly_users").await,
        cluster::identity(&elsewhere, "fly_users").await,
    );
    assert_eq!(
        (&ours.0, &ours.2),
        (&theirs.0, &theirs.2),
        "same database name and table OID"
    );
    assert_ne!(
        ours.1, theirs.1,
        "only system_identifier tells the clusters apart"
    );
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;
    db.close().await.unwrap();
    elsewhere.close().await.unwrap();
}

#[cfg(feature = "storage-postgres")]
mod cluster {
    use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
    use std::process::Command;
    use std::time::Duration;

    /// 镜像首次初始化数据目录要跑完整的 initdb，远长于事件等待上限。
    const CONTAINER_BOOT: Duration = Duration::from_secs(120);

    /// `compose.tools.yaml` 的 `postgres-faketime` 镜像起的独立集群，不改时间偏移；Drop 时删掉容器。
    pub(super) struct Cluster {
        name: String,
        pub(super) url: String,
    }

    impl Cluster {
        pub(super) async fn start() -> Self {
            let image = std::env::var("KXED_TEST_PG_FAKETIME_IMAGE").expect("KXED_TEST_PG_FAKETIME_IMAGE must name the image built by `docker compose --profile tools build postgres-faketime`");
            let name = format!("kxed-fly-cluster-{}", super::unique("pg").replace('_', "-"));
            let run = [
                "run",
                "-d",
                "--pull",
                "never",
                "--name",
                &name,
                "-p",
                "127.0.0.1::5432",
            ];
            let environment = ["-e", "POSTGRES_PASSWORD=kxed", "-e", "POSTGRES_DB=kxed"];
            docker(&[&run[..], &environment[..], &[image.as_str()]].concat());
            let mut cluster = Self {
                name,
                url: String::new(),
            };
            let port = docker(&["port", &cluster.name, "5432/tcp"]);
            let address = port.lines().next().expect("published port").trim();
            cluster.url = format!("postgres://postgres:kxed@{address}/kxed");
            cluster.wait_ready().await;
            cluster
        }

        /// 初始化阶段的临时服务器不监听 TCP，能经发布端口连上并执行查询才算就绪。
        async fn wait_ready(&self) {
            let ready = async {
                loop {
                    if let Ok(database) = sea_orm::Database::connect(self.url.as_str()).await {
                        if database.ping().await.is_ok() {
                            let _ = database.close().await;
                            return;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            };
            let booted = tokio::time::timeout(CONTAINER_BOOT, ready).await;
            booted.unwrap_or_else(|_| panic!("{} never accepted connections", self.name));
        }
    }

    impl Drop for Cluster {
        fn drop(&mut self) {
            let _ = Command::new("docker")
                .args(["rm", "-f", &self.name])
                .output();
        }
    }

    /// 库名、`system_identifier` 与表 OID，即 PostgreSQL 上库身份的三段。
    pub(super) async fn identity(
        database: &DatabaseConnection,
        table: &str,
    ) -> (String, String, String) {
        let query = format!("SELECT current_database()::text, (SELECT system_identifier FROM pg_control_system())::text, to_regclass('{table}')::oid::text");
        let statement = Statement::from_string(DbBackend::Postgres, query);
        let row = database.query_one_raw(statement).await.unwrap().unwrap();
        let text = |index| row.try_get_by_index::<String>(index).unwrap();
        (text(0), text(1), text(2))
    }

    fn docker(args: &[&str]) -> String {
        let output = Command::new("docker").args(args).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "docker {args:?}: {stderr}");
        String::from_utf8(output.stdout).unwrap()
    }
}
