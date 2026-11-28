//! `database.read_connection`：`ctx.read_db()` 在请求里取读连接，同一请求取过 `ctx.db()` 之后回到主库，下一个请求重新取读连接；SQLite 用两个库文件代替主从，PostgreSQL 主从在 `seaorm-replica` 轮次里运行。
#![cfg(any(feature = "seaorm-sqlite", feature = "seaorm-postgres"))]

use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{AppCtx, AppErr, ConfigLoader, ConfigRepository, RequestContext};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use kxed_plugins::seaorm::{AppCtxDatabase, SeaOrmPlugin};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

type PipelineSlot = Arc<Mutex<Option<SealedHttpPipeline>>>;

/// 在全部 plugin 登记完 transform 之后封口，测试拿到与 host 相同的业务路由层。
struct SealPipeline(PipelineSlot);

impl Plugin for SealPipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SeaOrmPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

/// 连接是哪一个：SQLite 读两个库文件里各自的 `marker` 表，PostgreSQL 看是否处在恢复（只读副本）状态。
async fn role(db: &DatabaseConnection) -> Result<String, AppErr> {
    let sql = match db.get_database_backend() {
        DbBackend::Postgres => {
            "SELECT CASE WHEN pg_is_in_recovery() THEN 'replica' ELSE 'primary' END AS name"
        }
        _ => "SELECT name FROM marker",
    };
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await?.expect("one row");
    Ok(row.try_get::<String>("", "name")?)
}

async fn read(ctx: AppCtx) -> Result<String, AppErr> {
    role(&*ctx.read_db()?).await
}

async fn written(ctx: AppCtx) -> Result<String, AppErr> {
    ctx.db()?;
    role(&*ctx.read_db()?).await
}

struct App {
    manager: PluginManager,
    http: Router,
}

impl App {
    async fn boot(repository: ConfigRepository) -> Self {
        let slot = PipelineSlot::default();
        let mut manager = PluginManager::new();
        manager.provide_framework_state(repository).unwrap();
        manager.register(SeaOrmPlugin::new()).unwrap();
        manager.register(SealPipeline(slot.clone())).unwrap();
        manager.boot().await.unwrap();
        let routes = Router::new()
            .route("/read", get(read))
            .route("/written", get(written));
        let sealed = slot.lock().unwrap().take().unwrap();
        let (http, _) = sealed
            .apply(PublicHttpGraphs::new(routes, None))
            .into_parts();
        Self { manager, http }
    }

    async fn get(&self, path: &str) -> String {
        let mut request = Request::get(path).body(Body::empty()).unwrap();
        let context = RequestContext::new(path, self.manager.app_state());
        request.extensions_mut().insert(context);
        let response = self.http.clone().oneshot(request).await.unwrap();
        assert!(
            response.status().is_success(),
            "{path}: {}",
            response.status()
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    fn ctx(&self) -> AppCtx {
        AppCtx::new(self.manager.app_state())
    }
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite {
    use super::*;

    fn file(directory: &tempfile::TempDir, name: &str) -> String {
        let path = directory.path().join(format!("{name}.sqlite"));
        format!("sqlite://{}?mode=rwc", path.display())
    }

    async fn marked(url: &str, name: &str) {
        let db = kxed_plugins::seaorm::sea_orm::Database::connect(url)
            .await
            .unwrap();
        db.execute_unprepared("CREATE TABLE marker (name TEXT NOT NULL)")
            .await
            .unwrap();
        let insert = format!("INSERT INTO marker (name) VALUES ('{name}')");
        db.execute_unprepared(&insert).await.unwrap();
        db.close().await.unwrap();
    }

    async fn repository(read_connection: Option<&str>) -> (tempfile::TempDir, ConfigRepository) {
        let directory = tempfile::tempdir().unwrap();
        let (primary, replica) = (file(&directory, "primary"), file(&directory, "replica"));
        marked(&primary, "primary").await;
        marked(&replica, "replica").await;
        let mut loader = ConfigLoader::testing()
            .with_override("database.url", primary)
            .unwrap()
            .with_override("database.connections.replica.url", replica)
            .unwrap();
        if let Some(name) = read_connection {
            loader = loader
                .with_override("database.read_connection", name)
                .unwrap();
        }
        (directory, loader.load().unwrap())
    }

    #[tokio::test]
    async fn read_db_takes_the_read_connection_until_the_request_touches_the_primary() {
        let (_directory, repository) = repository(Some("replica")).await;
        let mut app = App::boot(repository).await;
        assert_eq!(app.get("/read").await, "replica");
        assert_eq!(app.get("/written").await, "primary");
        assert_eq!(
            app.get("/read").await,
            "replica",
            "sticky ends with the request"
        );

        let ctx = app.ctx();
        ctx.db().unwrap();
        let outside = ctx.read_db().unwrap();
        assert_eq!(
            role(&outside).await.unwrap(),
            "replica",
            "no request scope, no sticky"
        );
        app.manager.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn read_db_is_the_primary_without_a_read_connection() {
        let (_directory, repository) = repository(None).await;
        let mut app = App::boot(repository).await;
        assert_eq!(app.get("/read").await, "primary");
        let ctx = app.ctx();
        assert!(Arc::ptr_eq(&ctx.read_db().unwrap(), &ctx.db().unwrap()));
        app.manager.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_read_connection_that_is_not_a_named_connection_fails_closed() {
        let repository = ConfigLoader::testing()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .with_override("database.read_connection", "replica")
            .unwrap()
            .load()
            .unwrap();
        let error = repository
            .config::<kxed_plugins::seaorm::DatabaseConfig>()
            .err()
            .expect("an unknown read connection is rejected");
        assert!(error.to_string().contains("read_connection"), "{error}");
        let mut manager = PluginManager::new();
        manager.provide_framework_state(repository).unwrap();
        manager.register(SeaOrmPlugin::new()).unwrap();
        let error = manager.boot().await.unwrap_err();
        assert!(error.is_configuration(), "{error}");
    }
}

/// 主库写入经流复制到达副本：新请求的 `read_db` 落在副本上并最终读到它，写过主库的请求读主库。
#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_PRIMARY_URL and KXED_TEST_SEAORM_REPLICA_URL of a streaming PostgreSQL pair"]
async fn postgres_read_db_reads_the_streaming_replica() {
    use kxed_core::testing::STORAGE_SETTLE;
    let primary =
        std::env::var("KXED_TEST_SEAORM_PRIMARY_URL").expect("set KXED_TEST_SEAORM_PRIMARY_URL");
    let replica =
        std::env::var("KXED_TEST_SEAORM_REPLICA_URL").expect("set KXED_TEST_SEAORM_REPLICA_URL");
    let repository = ConfigLoader::testing()
        .with_override("database.url", primary)
        .unwrap()
        .with_override("database.connections.replica.url", replica)
        .unwrap()
        .with_override("database.read_connection", "replica")
        .unwrap()
        .load()
        .unwrap();
    let mut app = App::boot(repository).await;
    assert_eq!(app.get("/read").await, "replica");
    assert_eq!(app.get("/written").await, "primary");

    let ctx = app.ctx();
    let db = ctx.db().unwrap();
    let token = std::process::id().to_string();
    db.execute_unprepared("CREATE TABLE IF NOT EXISTS kxed_replica_probe (token TEXT NOT NULL)")
        .await
        .unwrap();
    let insert = format!("INSERT INTO kxed_replica_probe (token) VALUES ('{token}')");
    db.execute_unprepared(&insert).await.unwrap();
    let probe = format!("SELECT COUNT(*) AS n FROM kxed_replica_probe WHERE token = '{token}'");
    let replicated = async {
        loop {
            let statement = Statement::from_string(DbBackend::Postgres, probe.clone());
            let row = ctx.read_db().unwrap().query_one_raw(statement).await;
            if let Ok(Some(row)) = row {
                if row.try_get::<i64>("", "n").unwrap() == 1 {
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(STORAGE_SETTLE, replicated)
        .await
        .expect("the row reaches the replica");
    db.execute_unprepared("DROP TABLE kxed_replica_probe")
        .await
        .unwrap();
    app.manager.shutdown().await.unwrap();
}
