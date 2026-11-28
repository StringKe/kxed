//! `database.connections.<name>`：随 plugin 建池与关池，`ctx.db_of(name)` 取用，两库互不可见；环境变量覆盖文件值；配错时 `config check` 与启动给出同一结论且不带连接串，任一具名连接建不起来时启动失败并关掉已建的池。
#![cfg(feature = "seaorm-sqlite")]

use kxed_core::plugin::{Plugin, PluginError, PluginManager, PluginPhase, ProcessLocalProbe};
use kxed_core::{AppCtx, ConfigLoader, ConfigRepository, ExposeSecret, StatusCode};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DbBackend, Statement};
use kxed_plugins::seaorm::{
    AppCtxDatabase, DatabaseConfig, SeaOrmPlugin, DATABASE_CONNECTION_MISSING,
};
use std::path::Path;
use std::process::Command;

fn repository(analytics: &str) -> ConfigRepository {
    ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.connections.analytics.url", analytics)
        .unwrap()
        .with_override("database.connections.analytics.max_connections", 2)
        .unwrap()
        .load()
        .unwrap()
}

async fn boot(repository: ConfigRepository) -> Result<PluginManager, PluginError> {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await?;
    Ok(manager)
}

#[tokio::test]
async fn named_connections_are_separate_databases() {
    let mut manager = boot(repository("sqlite::memory:")).await.unwrap();
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    analytics
        .execute_unprepared("CREATE TABLE visits (path TEXT NOT NULL)")
        .await
        .unwrap();
    analytics
        .execute_unprepared("INSERT INTO visits (path) VALUES ('/')")
        .await
        .unwrap();
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM visits");
    let row = analytics
        .query_one_raw(count.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 1);
    let main = ctx.db().unwrap();
    assert!(
        main.query_one_raw(count).await.is_err(),
        "the main database does not see the analytics tables"
    );

    let error = ctx.db_of("reports").unwrap_err();
    assert_eq!(
        (error.status(), error.code()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some(DATABASE_CONNECTION_MISSING)
        )
    );
    assert_eq!(
        (
            kxed_core::CallFailure::class(&error),
            kxed_core::CallFailure::may_have_executed(&error)
        ),
        (kxed_core::FailureClass::Settled, false)
    );
    manager.shutdown().await.unwrap();
}

/// `ctx.transaction_of(name, ..)` 与 `ctx.transaction(..)` 同形：提交落在具名库，出错时整段回滚，名字没配置时 500 `database_connection_missing`。
#[tokio::test]
async fn a_named_transaction_commits_on_that_database_and_rolls_back_on_error() {
    let mut manager = boot(repository("sqlite::memory:")).await.unwrap();
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    analytics
        .execute_unprepared("CREATE TABLE visits (path TEXT NOT NULL)")
        .await
        .unwrap();
    ctx.transaction_of("analytics", 3, |txn| async move {
        txn.execute_unprepared("INSERT INTO visits (path) VALUES ('/')")
            .await?;
        Ok(())
    })
    .await
    .unwrap();
    let refused: Result<(), kxed_core::AppErr> = ctx
        .transaction_of("analytics", 3, |txn| async move {
            txn.execute_unprepared("INSERT INTO visits (path) VALUES ('/later')")
                .await?;
            Err(kxed_core::AppErr::bad_request("rejected"))
        })
        .await;
    assert_eq!(refused.unwrap_err().status(), StatusCode::BAD_REQUEST);
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM visits");
    let row = analytics.query_one_raw(count).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 1);
    let missing: Result<(), kxed_core::AppErr> = ctx
        .transaction_of("reports", 3, |_txn| async move { Ok(()) })
        .await;
    assert_eq!(
        missing.unwrap_err().code(),
        Some(DATABASE_CONNECTION_MISSING)
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_misconfigured_named_connection_fails_the_check_and_start_alike() {
    let repository = repository("oracle://scott:hunter2@db.internal/app");
    let probe = ProcessLocalProbe::new(repository.clone(), Vec::new());
    let checked = <SeaOrmPlugin as Plugin>::check_type_config(&probe)
        .expect_err("the config check rejects the analytics url")
        .to_string();
    assert!(checked.contains("connections.analytics"), "{checked}");
    assert!(!checked.contains("hunter2"), "{checked}");

    let Err(error) = boot(repository).await else {
        panic!("startup accepted an unsupported analytics url");
    };
    let started = error.to_string();
    assert!(
        matches!(
            error,
            PluginError::Lifecycle {
                phase: PluginPhase::Build,
                ..
            }
        ),
        "{started}"
    );
    assert!(started.contains("connections.analytics"), "{started}");
    assert!(!started.contains("hunter2"), "{started}");
}

/// 具名连接建不起来时启动失败，已建的主池随之关闭，关闭失败会出现在错误里。
#[tokio::test]
async fn a_named_connection_that_cannot_connect_fails_startup() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent").join("analytics.sqlite");
    let url = format!("sqlite://{}?mode=rwc", missing.display());
    let Err(error) = boot(repository(&url)).await else {
        panic!("startup accepted an analytics database in a missing directory");
    };
    let started = error.to_string();
    assert!(started.contains("named database `analytics`"), "{started}");
    assert!(!started.contains("rollback also failed"), "{started}");
}

const CHILD_ROOT: &str = "KXED_TEST_SEAORM_CHILD_NAMED_PRECEDENCE_ROOT";
const ANALYTICS_URL: &str = "KXED__DATABASE__CONNECTIONS__ANALYTICS__URL";

/// 子进程里加载：环境变量覆盖文件里同名连接的 url，文件里的其余键照常生效，建池落在环境变量指向的库上。
async fn load_with_environment(root: &Path) {
    let repository = ConfigLoader::new()
        .root(root)
        .config_dir(root.join("config"))
        .read_dotenv(false)
        .load()
        .unwrap();
    let config = repository.config::<DatabaseConfig>().unwrap();
    let analytics = &config.connections["analytics"];
    let expected = std::env::var(ANALYTICS_URL).unwrap();
    assert_eq!(analytics.url.expose_secret(), expected);
    assert_eq!(
        analytics.max_connections,
        Some(2),
        "the file keys still apply"
    );
    let shown = format!("{:?}", analytics.url);
    assert!(!shown.contains("from-env"), "{shown}");

    let mut manager = boot(repository).await.unwrap();
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    analytics
        .execute_unprepared("CREATE TABLE visits (path TEXT NOT NULL)")
        .await
        .unwrap();
    manager.shutdown().await.unwrap();
    assert!(root.join("from-env.sqlite").exists());
    assert!(!root.join("from-file.sqlite").exists());
}

#[tokio::test]
async fn the_environment_overrides_a_named_connection_from_the_file() {
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        return load_with_environment(Path::new(&root)).await;
    }
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "database")
        .expect("the database section is registered");
    assert!(
        check.secret_keys.contains(&"connections"),
        "config show hides every named connection"
    );

    let root = tempfile::tempdir().unwrap();
    let url = |name: &str| format!("sqlite://{}?mode=rwc", root.path().join(name).display());
    let config = root.path().join("config");
    std::fs::create_dir(&config).unwrap();
    let file = format!(
        "url = \"sqlite::memory:\"\n\n[connections.analytics]\nurl = \"{}\"\nmax_connections = 2\n",
        url("from-file.sqlite")
    );
    std::fs::write(config.join("database.toml"), file).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "the_environment_overrides_a_named_connection_from_the_file",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD_ROOT, root.path())
        .env(ANALYTICS_URL, url("from-env.sqlite"))
        .env_remove("KXED_ENV")
        .status()
        .unwrap();
    assert!(status.success());
}
