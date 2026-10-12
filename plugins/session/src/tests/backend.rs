use crate::{
    SessionBackendKind, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn boot(harness: PluginHarness) -> Result<SessionStoreLocality, String> {
    let mut running = harness.boot().await.map_err(|error| error.to_string())?;
    let locality = running
        .require_state::<SessionStoreScope>()
        .unwrap()
        .locality();
    running.shutdown().await.unwrap();
    Ok(locality)
}

#[test]
fn backend_defaults_to_auto_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.config::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Auto);

    let layered = ConfigLoader::testing()
        .with_default("session.backend", "redis")
        .unwrap()
        .with_override("session.backend", "memory")
        .unwrap()
        .load()
        .unwrap();
    let config = layered.config::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Memory);

    let error = ConfigLoader::testing()
        .with_override("session.backend", "sql")
        .unwrap()
        .load()
        .unwrap()
        .config::<SessionConfig>()
        .err()
        .expect("an unknown backend must fail closed")
        .to_string();
    for choice in ["auto", "memory", "redis", "database"] {
        assert!(error.contains(choice), "{error}");
    }
}

/// 没有注册 `RedisPlugin` 时 `auto` 落在进程内 memory。
#[tokio::test]
async fn auto_without_a_redis_plugin_selects_memory() {
    let harness = PluginHarness::new().plugin(SessionPlugin::new());
    assert_eq!(boot(harness).await, Ok(SessionStoreLocality::ProcessLocal));
}

/// 集群里 `auto` 找不到共享后端时不静默退化成每进程一份，启动按配置错误失败并给出出路。
#[tokio::test]
async fn auto_falling_back_to_memory_in_an_unacknowledged_cluster_fails_closed() {
    let harness = || {
        PluginHarness::new()
            .topology(ProcessTopology::cluster())
            .plugin(SessionPlugin::new())
    };
    let category = harness().boot().await.err().expect("must fail closed");
    assert!(category.is_configuration(), "{category}");
    let error = boot(harness()).await.expect_err("must fail closed");
    assert!(
        error.contains("redis.url") && error.contains("fabric.allow_process_local = [\"session\"]"),
        "{error}"
    );
}

/// 自带 store 的构造器不读 `session.backend`，显式写了别的值说明配置与代码不一致。
#[tokio::test]
async fn a_backend_value_beside_an_explicit_store_fails_build() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "memory")
        .plugin(SessionPlugin::backend(crate::MokaStore::new(16, 16)));
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("session.backend only applies"), "{error}");
}

#[cfg(not(feature = "redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("session-redis"), "{error}");
}

#[cfg(not(feature = "storage-sql"))]
#[tokio::test]
async fn database_without_sql_storage_names_the_facade_features() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "database")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("`seaorm-*`"), "{error}");
    assert!(error.contains("`storage-sqlite`"), "{error}");
    assert!(error.contains("SeaOrmPlugin"), "{error}");
}

#[cfg(feature = "storage-sqlite")]
mod database {
    use super::boot;
    use crate::{SessionPlugin, SessionStoreHandle, SessionStoreLocality};
    use kxed_core::testing::PluginHarness;
    use kxed_core::ProcessTopology;
    use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
    use kxed_plugin_seaorm::SeaOrmPlugin;

    fn harness() -> PluginHarness {
        PluginHarness::new()
            .config_override("session.backend", "database")
            .config_override("database.url", "sqlite::memory:")
            .plugin(SeaOrmPlugin::new())
            .plugin(SessionPlugin::new())
    }

    /// 只改配置就换成数据库 session：start 时建表，内存 SQLite 按进程内 store 判定。
    #[tokio::test]
    async fn the_database_backend_creates_its_table_on_the_seaorm_connection() {
        let mut running = harness().boot().await.unwrap();
        assert!(running.state::<SessionStoreHandle>().is_some());
        let scope = running.require_state::<crate::SessionStoreScope>().unwrap();
        assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
        let database = running.require_state::<DatabaseConnection>().unwrap();
        database
            .execute_unprepared("SELECT COUNT(*) FROM kxed_session_records")
            .await
            .unwrap();
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn the_database_backend_without_seaorm_names_the_missing_plugin() {
        let harness = PluginHarness::new()
            .config_override("session.backend", "database")
            .plugin(SessionPlugin::new());
        let error = boot(harness).await.expect_err("must fail closed");
        assert!(
            error.contains("session.backend = \"database\" requires SeaOrmPlugin"),
            "{error}"
        );
    }

    /// 缺 SeaOrmPlugin 时报出要开的 facade feature，而不是图解析的通用 capability 缺失；`config check` 预检与启动报同一条。
    #[tokio::test]
    async fn the_database_entry_without_seaorm_names_the_facade_features() {
        use kxed_core::plugin::{Plugin, ProcessLocalProbe};
        let probe = ProcessLocalProbe::new(
            kxed_core::ConfigLoader::testing().load().unwrap(),
            Vec::new(),
        );
        let checked = SessionPlugin::database()
            .check_config(&probe)
            .expect_err("the check must fail")
            .to_string();
        let harness = || PluginHarness::new().plugin(SessionPlugin::database());
        let category = harness().boot().await.err().expect("must fail closed");
        assert!(category.is_configuration(), "{category}");
        let error = boot(harness()).await.expect_err("must fail closed");
        for message in [&checked, &error] {
            assert!(
                message.contains("SessionPlugin::database requires SeaOrmPlugin"),
                "{message}"
            );
            assert!(message.contains("`seaorm-*`"), "{message}");
        }
        assert!(error.contains(&checked), "{error}\n{checked}");
    }

    /// 文件库可被连同一个库的每个进程读到：集群里判为共享 store、不降级，session 经 HTTP 写入后下一次请求读回。
    #[tokio::test]
    async fn a_file_database_backend_is_shared_in_a_cluster_and_keeps_sessions() {
        use crate::tests::support::{body, counter, request};
        use axum::http::header::SET_COOKIE;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sessions.sqlite");
        let mut running = PluginHarness::new()
            .topology(ProcessTopology::cluster())
            .config_override("session.backend", "database")
            .config_override(
                "database.url",
                format!("sqlite://{}?mode=rwc", file.display()),
            )
            .plugin(SeaOrmPlugin::new())
            .plugin(SessionPlugin::new())
            .boot_http(
                axum::Router::new().route("/", axum::routing::get(counter)),
                None,
            )
            .await
            .unwrap();
        let scope = running.require_state::<crate::SessionStoreScope>().unwrap();
        assert_eq!(scope.locality(), SessionStoreLocality::Shared);
        assert!(!scope.is_degraded());

        let router = running.http().unwrap();
        let first = router.clone().oneshot(request(None)).await.unwrap();
        let cookie = first.headers().get(SET_COOKIE).unwrap().to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        assert_eq!(body(first.into_body()).await, "0");
        let second = router.oneshot(request(Some(&cookie))).await.unwrap();
        assert_eq!(body(second.into_body()).await, "1");
        running.shutdown().await.unwrap();
    }

    /// 内存 SQLite 在集群里同样是每进程一份，与 memory 后端一样拒绝启动。
    #[tokio::test]
    async fn an_in_memory_database_backend_fails_closed_in_a_cluster() {
        let error = boot(harness().topology(ProcessTopology::cluster()))
            .await
            .expect_err("must fail closed");
        assert!(error.contains("fabric.allow_process_local"), "{error}");
    }

    /// `database()` 与 `backend = "database"` 是同一种 store，写了这个值不算配置与代码不一致；其他值仍拒绝。
    #[tokio::test]
    async fn the_database_constructor_accepts_the_database_value_only() {
        let database = |backend: &str| {
            PluginHarness::new()
                .config_override("session.backend", backend)
                .config_override("database.url", "sqlite::memory:")
                .plugin(SeaOrmPlugin::new())
                .plugin(SessionPlugin::database())
        };
        assert_eq!(
            boot(database("database")).await.unwrap(),
            SessionStoreLocality::ProcessLocal
        );
        let error = boot(database("memory"))
            .await
            .expect_err("must fail closed");
        assert!(error.contains("session.backend only applies"), "{error}");
    }
}

#[cfg(feature = "redis")]
mod redis {
    use super::boot;
    use crate::{SessionPlugin, SessionStoreLocality};
    use kxed_core::testing::PluginHarness;
    use kxed_plugin_redis::{RedisPlugin, RedisPool};

    /// `redis.url` 为空时 `RedisPlugin` 不提供连接池，`auto` 落在 memory。
    #[tokio::test]
    async fn auto_with_an_empty_redis_url_selects_memory() {
        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        let scope = running.require_state::<crate::SessionStoreScope>().unwrap();
        assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn redis_without_a_pool_names_the_missing_url() {
        for harness in [
            PluginHarness::new().plugin(RedisPlugin::new()),
            PluginHarness::new(),
        ] {
            let harness = harness
                .config_override("session.backend", "redis")
                .plugin(SessionPlugin::new());
            let error = boot(harness).await.expect_err("must fail closed");
            assert!(
                error.contains("session.backend = \"redis\" requires redis.url"),
                "{error}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn auto_selects_the_shared_redis_store_when_a_pool_exists() {
        let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
            .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
        let harness = PluginHarness::new()
            .topology(kxed_core::ProcessTopology::cluster())
            .config_override("redis.url", url)
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::new());
        assert_eq!(boot(harness).await, Ok(SessionStoreLocality::Shared));
    }
}
