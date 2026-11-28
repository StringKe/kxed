use super::{server, unique_table};
use crate::seaorm::pool::identity::MISMATCH;
use crate::seaorm::SeaOrmPlugin;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::STORAGE_SETTLE;
use kxed_core::ConfigLoader;
use sea_orm::{ConnectionTrait, Database, DbBackend};

/// 同一服务器上的临时库；用例中途 panic 也删掉它。
struct SiblingDatabase {
    name: String,
    url: String,
    admin: String,
}

impl SiblingDatabase {
    async fn create(admin: &str) -> Self {
        let name = unique_table("kxed_seaorm_other");
        let database = Database::connect(admin).await.unwrap();
        let create = format!("CREATE DATABASE {name}");
        database.execute_unprepared(&create).await.unwrap();
        database.close().await.unwrap();
        Self {
            url: sibling_url(admin, &name),
            admin: admin.to_owned(),
            name,
        }
    }
}

impl Drop for SiblingDatabase {
    fn drop(&mut self) {
        let name = self.name.clone();
        let dropped = run_cleanup(self.admin.clone(), move |backend| {
            // PostgreSQL 的后端进程在连接池关闭后才退出，`FORCE` 免得 DROP 撞上尚未退出的会话。
            let force = match backend {
                DbBackend::Postgres => " WITH (FORCE)",
                _ => "",
            };
            format!("DROP DATABASE IF EXISTS {name}{force}")
        });
        settle(dropped, "the temporary database", &self.name);
    }
}

/// Drop 不能 await，所以另起线程与 runtime 执行清理语句，返回是否执行成功。
fn run_cleanup(admin: String, sql: impl FnOnce(DbBackend) -> String + Send + 'static) -> bool {
    let done = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let cleanup = async {
            let Ok(database) = Database::connect(admin.as_str()).await else {
                return false;
            };
            let sql = sql(database.get_database_backend());
            database.execute_unprepared(&sql).await.is_ok()
        };
        runtime.block_on(async {
            tokio::time::timeout(STORAGE_SETTLE, cleanup)
                .await
                .unwrap_or(false)
        })
    })
    .join();
    matches!(done, Ok(true))
}

fn settle(dropped: bool, what: &str, name: &str) {
    if std::thread::panicking() {
        if !dropped {
            eprintln!("could not drop {what} {name}");
        }
    } else {
        assert!(dropped, "drop {what} {name}");
    }
}

/// 把 URL 的库名换成同一服务器上的另一个库，凭据、主机与查询参数不变。
fn sibling_url(url: &str, database: &str) -> String {
    let authority = url.find("://").unwrap() + 3;
    let start = authority + url[authority..].find('/').unwrap() + 1;
    let end = url[start..].find('?').map_or(url.len(), |end| start + end);
    format!("{}{database}{}", &url[..start], &url[end..])
}

/// 应用交进来的池连着同一服务器上的另一个库：ready 以配置错误失败，错误文本不带 URL 与凭据。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_supplied_pool_on_a_sibling_database_fails_ready() {
    let url = server();
    let sibling = SiblingDatabase::create(&url).await;
    let supplied = Database::connect(sibling.url.as_str()).await.unwrap();
    let error = boot(&url, SeaOrmPlugin::from_connection(supplied))
        .await
        .err()
        .expect("a pool on another database must not reach ready");
    let shown = error.to_string();
    assert!(error.is_configuration(), "{shown}");
    assert!(shown.contains(MISMATCH), "{shown}");
    assert!(!shown.contains(&sibling.name), "{shown}");
    assert!(!shown.contains(&url), "{shown}");
}

async fn boot(
    url: &str,
    plugin: SeaOrmPlugin,
) -> Result<PluginManager, kxed_core::plugin::PluginError> {
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(plugin).unwrap();
    manager.boot().await.map(|()| manager)
}

/// 只有 LOGIN 权限的临时角色，取不到服务器身份时用来区分两种入口；集群级对象，用例中途 panic 也删掉它。
#[cfg(feature = "seaorm-postgres")]
struct LimitedRole {
    name: String,
    admin: String,
}

#[cfg(feature = "seaorm-postgres")]
impl LimitedRole {
    const PASSWORD: &'static str = "kxed-limited-role";

    async fn create(admin: &str) -> Self {
        let name = unique_table("kxed_seaorm_role");
        let database = Database::connect(admin).await.unwrap();
        let create = format!("CREATE ROLE {name} LOGIN PASSWORD '{}'", Self::PASSWORD);
        database.execute_unprepared(&create).await.unwrap();
        database.close().await.unwrap();
        Self {
            name,
            admin: admin.to_owned(),
        }
    }

    /// 同一 URL 换成本角色登录，主机、库与查询参数不变。
    fn url(&self, url: &str) -> String {
        let user = url.find("://").unwrap() + 3;
        let host = user + url[user..].find('@').unwrap();
        let (scheme, rest) = (&url[..user], &url[host..]);
        format!("{scheme}{}:{}{rest}", self.name, Self::PASSWORD)
    }
}

#[cfg(feature = "seaorm-postgres")]
impl Drop for LimitedRole {
    fn drop(&mut self) {
        let name = self.name.clone();
        let dropped = run_cleanup(self.admin.clone(), move |_| {
            format!("DROP ROLE IF EXISTS {name}")
        });
        settle(dropped, "the temporary role", &self.name);
    }
}

/// 库里收回 `pg_control_system()` 后服务器身份取不到：`new()` 的两个池按同一个 `database.url` 建立，只比库名，照常到 ready；`from_connection` 交进来的池要比服务器，ready 失败。
#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL test database"]
async fn only_a_supplied_pool_is_compared_by_server() {
    let admin = super::server_with("postgres");
    let role = LimitedRole::create(&admin).await;
    let sibling = SiblingDatabase::create(&admin).await;
    let owner = Database::connect(sibling.url.as_str()).await.unwrap();
    owner
        .execute_unprepared("REVOKE EXECUTE ON FUNCTION pg_control_system() FROM PUBLIC")
        .await
        .unwrap();
    owner.close().await.unwrap();
    let url = role.url(&sibling.url);

    let mut manager = boot(&url, SeaOrmPlugin::new())
        .await
        .expect("new() compares database names only");
    assert!(manager.readiness().is_ready());
    manager.shutdown().await.unwrap();

    let supplied = Database::connect(url.as_str()).await.unwrap();
    let error = boot(&url, SeaOrmPlugin::from_connection(supplied))
        .await
        .err()
        .expect("a supplied pool is compared by server");
    let shown = error.to_string();
    assert!(shown.contains("database identity check failed"), "{shown}");
}
