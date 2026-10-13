use super::{server, unique_table};
use crate::identity::MISMATCH;
use crate::SeaOrmPlugin;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::STORAGE_SETTLE;
use kxed_core::ConfigLoader;
use sea_orm::{ConnectionTrait, Database, DbBackend};

/// 同一服务器上的临时库；用例中途 panic 也删掉它。Drop 不能 await，所以另起线程与 runtime 执行 DROP。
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
        let (admin, name) = (self.admin.clone(), self.name.clone());
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let drop_database = async {
                let Ok(database) = Database::connect(admin.as_str()).await else {
                    return false;
                };
                // PostgreSQL 的后端进程在连接池关闭后才退出，`FORCE` 免得 DROP 撞上尚未退出的会话。
                let force = match database.get_database_backend() {
                    DbBackend::Postgres => " WITH (FORCE)",
                    _ => "",
                };
                let sql = format!("DROP DATABASE IF EXISTS {name}{force}");
                database.execute_unprepared(&sql).await.is_ok()
            };
            runtime.block_on(async {
                tokio::time::timeout(STORAGE_SETTLE, drop_database)
                    .await
                    .unwrap_or(false)
            })
        })
        .join();
        let dropped = matches!(dropped, Ok(true));
        if std::thread::panicking() {
            if !dropped {
                eprintln!("could not drop the temporary database {}", self.name);
            }
        } else {
            assert!(dropped, "drop the temporary database {}", self.name);
        }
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
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_supplied_pool_on_a_sibling_database_fails_ready() {
    let url = server();
    let sibling = SiblingDatabase::create(&url).await;
    let supplied = Database::connect(sibling.url.as_str()).await.unwrap();
    let repository = ConfigLoader::testing()
        .with_override("database.url", url.as_str())
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager
        .register(SeaOrmPlugin::from_connection(supplied))
        .unwrap();
    let error = manager
        .boot()
        .await
        .expect_err("a pool on another database must not reach ready");
    let shown = error.to_string();
    assert!(error.is_configuration(), "{shown}");
    assert!(shown.contains(MISMATCH), "{shown}");
    assert!(!shown.contains(&sibling.name), "{shown}");
    assert!(!shown.contains(&url), "{shown}");
}
