//! 事务开在账户表以外的库上时 `delete_user_within` 与 `delete_current_within` 都 500 `account_transaction_database_mismatch`，两个库里的账户都不动：
//! 同一服务器上的另一个库（没有账户表、按同样迁移建了账户表且有同 id 的账户），以及 PostgreSQL 另一个集群上同名、同表 OID 的库。

use super::confirm::signed_in;
use super::{account_id, accounts, harness, refused, unique};
use crate::{users, SeaOrmAccounts};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::Identity;
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, EntityTrait, Set, TransactionTrait,
};

/// 两个删除入口都在 `elsewhere` 的事务里被拒，账户表里的账户还在。
async fn refused_elsewhere(
    running: &RunningPluginHarness,
    elsewhere: &DatabaseConnection,
    own: &Identity,
) {
    let accounts = accounts(running);
    let id = account_id(own.subject());
    let transaction = elsewhere.begin().await.unwrap();
    let by_id = refused(accounts.delete_user_within(&transaction, id).await);
    let current = refused(accounts.delete_current_within(&transaction, own).await);
    transaction.rollback().await.unwrap();
    for refusal in [by_id, current] {
        assert_eq!(
            refusal,
            (500, "account_transaction_database_mismatch".to_owned())
        );
    }
    let kept = accounts.find_by_id(id).await.unwrap();
    assert!(kept.is_some(), "the account table keeps the account");
}

async fn mirrored_account(elsewhere: &DatabaseConnection, id: i64) -> bool {
    let found = users::Entity::find_by_id(id).one(elsewhere).await.unwrap();
    found.is_some()
}

/// 把 URL 的库名换成同一服务器上的另一个库，凭据、主机与查询参数不变。
fn sibling_url(url: &str, name: &str) -> String {
    let (base, query) = url
        .split_once('?')
        .map_or((url, ""), |(base, query)| (base, query));
    let (server, _) = base.rsplit_once('/').expect("the URL names a database");
    match query {
        "" => format!("{server}/{name}"),
        query => format!("{server}/{name}?{query}"),
    }
}

/// 同一服务器上的另一个库：先是没有账户表，再按同样迁移建表并写入同 id 的账户，两次都拒绝。
pub(super) async fn another_database_of_the_same_server(url: &str) {
    let mut running = Box::pin(harness(url).boot()).await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let own = signed_in(&running, &unique("mona")).await;
    let name = format!("kxed_auth_within_{}", unique("db").replace('-', "_"));
    let create = format!("CREATE DATABASE {name}");
    database.execute_unprepared(&create).await.unwrap();
    let elsewhere = Database::connect(sibling_url(url, &name)).await.unwrap();
    refused_elsewhere(&running, &elsewhere, &own).await;

    SeaOrmAccounts::migrate(&elsewhere).await.unwrap();
    let id = account_id(own.subject());
    let row = users::ActiveModel {
        id: Set(id),
        username: Set(unique("mirror")),
        password_hash: Set("unused".to_owned()),
        security_stamp: Set("unused".to_owned()),
        disabled: Set(false),
        totp_secret: Set(None),
        totp_last_step: Set(0),
    };
    users::Entity::insert(row).exec(&elsewhere).await.unwrap();
    refused_elsewhere(&running, &elsewhere, &own).await;
    assert!(
        mirrored_account(&elsewhere, id).await,
        "nothing is deleted in the other database"
    );

    elsewhere.close().await.unwrap();
    let force = match database.get_database_backend() {
        DbBackend::Postgres => " WITH (FORCE)",
        _ => "",
    };
    let drop = format!("DROP DATABASE {name}{force}");
    database.execute_unprepared(&drop).await.unwrap();
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 两台刚 initdb 的集群按同样顺序启动同一组 plugin：库名、`kxed_users` 的 OID 与账户 id 都相同，只有 `system_identifier` 不同。
#[cfg(feature = "storage-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_PG_FAKETIME_IMAGE naming the image built by `docker compose --profile tools build postgres-faketime`"]
async fn postgres_a_transaction_on_another_cluster_is_refused() {
    let (home, other) = (
        cluster::Cluster::start().await,
        cluster::Cluster::start().await,
    );
    let mut running = Box::pin(harness(&home.url).boot()).await.unwrap();
    let mut mirror = Box::pin(harness(&other.url).boot()).await.unwrap();
    let own = signed_in(&running, "mona").await;
    let twin = signed_in(&mirror, "mona").await;
    assert_eq!(own.subject(), twin.subject());
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let elsewhere = mirror.require_state::<DatabaseConnection>().unwrap();
    let (ours, theirs) = (
        cluster::identity(&database, "kxed_users").await,
        cluster::identity(&elsewhere, "kxed_users").await,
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

    refused_elsewhere(&running, &elsewhere, &own).await;
    assert!(mirrored_account(&elsewhere, account_id(twin.subject())).await);
    mirror.shutdown().await.unwrap();
    running.shutdown().await.unwrap();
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
            let name = format!("kxed-auth-cluster-{}", super::unique("pg"));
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
