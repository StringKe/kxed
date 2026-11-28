use kxed::plugins::cache::{CacheLocality, CachePlugin};
use kxed::plugins::notify::NotifyPlugin;
use kxed::plugins::openapi::{routes, utoipa};
use kxed::plugins::redis::RedisPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::prelude::*;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

static CACHE_PROBES: AtomicU64 = AtomicU64::new(0);
static CACHE_PROCESS: LazyLock<u64> = LazyLock::new(|| RandomState::new().hash_one(()));

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct ResourceStatus {
    visits: u64,
    #[schema(example = "process_local")]
    backend: &'static str,
    cache: &'static str,
    database: &'static str,
    redis: &'static str,
}

/// RedisPlugin 总是注册：`redis.url` 为空时不提供连接池；Cache、Session 与限流在 external 环境 overlay 里显式写 `backend = "redis"`，其余环境用缺省的进程内实现。
pub(super) fn install(app: App) -> App {
    app.routes(|router| {
        router.api(routes!(status));
    })
    .plugin(RedisPlugin::new())
    .plugin(SeaOrmPlugin::new().migrate::<super::notice::Migrator>(super::notice::lock()))
    .plugin(NotifyPlugin::new())
    .plugin(SecurityPlugin::new())
    .plugin(CachePlugin::new())
    .plugin(SessionPlugin::new())
}

#[utoipa::path(
    get, path = "/plugins", tag = "service", security(()),
    responses((status = 200, body = ResourceStatus), (status = 503, description = "A data source is temporarily unavailable")),
)]
pub(super) async fn status(session: Session, ctx: AppCtx) -> Result<Json<ResourceStatus>, AppErr> {
    let visits = session
        .get::<u64>("visits")
        .await?
        .unwrap_or_default()
        .saturating_add(1);
    session.insert("visits", visits).await?;

    let cache = ctx.cache()?;
    // 容器进程可能同为 PID 1，共享缓存的探测 key 必须区分进程实例。
    let probe = CACHE_PROBES.fetch_add(1, Ordering::Relaxed);
    let key = cache_probe_key(*CACHE_PROCESS, probe);
    let value = probe.to_le_bytes();
    cache.insert(key.as_str(), value.as_slice()).await?;
    let cached = cache.get(&key).await?;
    cache.invalidate(&key).await?;
    if cached.as_deref() != Some(value.as_slice()) {
        return Err(AppErr::internal("cache verification failed"));
    }

    let backend = match ctx.cache_scope()?.locality() {
        CacheLocality::ProcessLocal => "process_local",
        CacheLocality::Shared => "shared",
    };
    let redis = match ctx.redis() {
        Ok(_) => "ready",
        Err(_) => "not_configured",
    };
    let database = ctx.db()?;
    database.ping().await?;

    Ok(Json(ResourceStatus {
        visits,
        backend,
        cache: "ready",
        database: "ready",
        redis,
    }))
}

fn cache_probe_key(process: u64, probe: u64) -> String {
    format!("full-backend:resource-check:{process:016x}:{probe}")
}

/// 配置根取编译期 crate 目录只为仓库内从任意目录启动；image 与部署经 `KXED_CONFIG_DIR` 指定配置目录。
pub(super) fn config_loader() -> ConfigLoader {
    ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::crypto::AppConfig;
    use kxed::plugins::redis::RedisConfig;
    use kxed::plugins::seaorm::DatabaseConfig;
    use kxed::plugins::session::{CookieProtection, SessionConfig};

    /// session cookie 密钥只从 `app.key` 派生，配置里不能另带一把显式 key。
    fn derives_the_cookie_key(session: &SessionConfig) -> bool {
        matches!(
            session.cookie.protection,
            CookieProtection::Signed { key: None, .. }
        )
    }

    fn has_app_key(repository: &kxed::config::ConfigRepository) -> bool {
        repository
            .config::<AppConfig>()
            .unwrap()
            .keys()
            .next()
            .is_some()
    }

    #[kxed::tokio::test]
    async fn cache_probes_from_distinct_processes_do_not_invalidate_each_other() {
        use kxed::plugins::cache::Cache;
        use kxed::testing::PluginHarness;

        let mut running = PluginHarness::new()
            .plugin(CachePlugin::new())
            .boot()
            .await
            .unwrap();
        let cache = running.state::<Cache>().unwrap();
        let first = cache_probe_key(1, 0);
        let second = cache_probe_key(2, 0);
        let value = 0_u64.to_le_bytes();
        cache
            .insert(first.as_str(), value.as_slice())
            .await
            .unwrap();
        cache
            .insert(second.as_str(), value.as_slice())
            .await
            .unwrap();
        assert_eq!(
            cache.get(&first).await.unwrap().as_deref(),
            Some(value.as_slice())
        );
        cache.invalidate(&first).await.unwrap();
        assert_eq!(
            cache.get(&second).await.unwrap().as_deref(),
            Some(value.as_slice())
        );
        cache.invalidate(&second).await.unwrap();
        running.shutdown().await.unwrap();
    }

    #[test]
    fn local_configuration_is_self_contained_and_cookie_safe() {
        let repository = repository("local").load().unwrap();
        assert!(!repository.config::<RedisConfig>().unwrap().is_configured());
        assert_eq!(
            repository.get::<String>("database.url").unwrap(),
            "sqlite::memory:"
        );
        let session = repository.config::<SessionConfig>().unwrap();
        assert!(!session.cookie.secure);
        assert!(derives_the_cookie_key(&session));
        assert!(has_app_key(&repository));
    }

    #[test]
    fn external_configuration_fails_closed_without_secrets() {
        let external = repository("external").load().unwrap();
        assert!(external.config::<DatabaseConfig>().is_err());
        assert!(derives_the_cookie_key(
            &external.config::<SessionConfig>().unwrap()
        ));
        assert!(!has_app_key(&external));
    }

    #[test]
    fn production_configuration_requires_an_injected_app_key() {
        let production = repository("production").load().unwrap();
        assert!(!has_app_key(&production));
        let injected = repository("production")
            .with_override("app.key", "c2Vzc2lvbi1rZXktaW5qZWN0ZWQtYnktdGhlLWRlcGxveW1lbnQtc2VjcmV0LW1hbmFnZXItNjQtYnl0ZXMhIQ==")
            .unwrap()
            .load()
            .unwrap();
        assert!(has_app_key(&injected));
        let session = injected.config::<SessionConfig>().unwrap();
        assert!(session.cookie.secure);
        assert!(derives_the_cookie_key(&session));
        assert_eq!(session.cookie.name, "kxed_full_backend");
    }

    fn repository(environment: &str) -> ConfigLoader {
        config_loader()
            .environment(environment)
            .unwrap()
            .read_dotenv(false)
            .read_process_environment(false)
    }
}
