use kxed::plugins::cache::{Cache, CacheLocality, CachePlugin, CacheScope};
use kxed::plugins::redis::{RedisPlugin, RedisPool};
use kxed::plugins::seaorm::{DatabaseConnection, DbError, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{Session, SessionError, SessionPlugin};
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

static CACHE_PROBES: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct ResourceStatus {
    visits: u64,
    #[schema(example = "process_local")]
    backend: &'static str,
    cache: &'static str,
    database: &'static str,
    redis: &'static str,
}

pub(super) fn load_runtime() -> kxed::Result<RuntimeConfig> {
    super::access::runtime(|| Ok(config_loader()))
}

/// RedisPlugin 总是注册：`redis.url` 为空时不提供连接池，Cache、Session 与限流的 `backend = "auto"` 落到进程内实现。
pub(super) fn install(app: App) -> App {
    app.routes(|router| {
        router.route("/plugins", get(status));
    })
    .plugin(RedisPlugin::new())
    .plugin(SeaOrmPlugin::new())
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
        .await
        .map_err(SessionError::from)?
        .unwrap_or_default()
        .saturating_add(1);
    session
        .insert("visits", visits)
        .await
        .map_err(SessionError::from)?;

    let cache = ctx.require_state::<Cache>()?;
    // 每个请求独占一个 key：并发探测共享固定 key 时会读到彼此的写入；Redis 后端下多个进程共用 key 空间，key 带进程号。
    let probe = CACHE_PROBES.fetch_add(1, Ordering::Relaxed);
    let key = format!("full-backend:resource-check:{}:{probe}", std::process::id());
    let value = probe.to_le_bytes();
    cache.insert(key.as_str(), value.as_slice()).await?;
    let cached = cache.get(&key).await?;
    cache.invalidate(&key).await?;
    if cached.as_deref() != Some(value.as_slice()) {
        return Err(internal("cache verification failed"));
    }

    let backend = match ctx.require_state::<CacheScope>()?.locality() {
        CacheLocality::ProcessLocal => "process_local",
        CacheLocality::Shared => "shared",
    };
    let redis = match ctx.state::<RedisPool>() {
        Some(_) => "ready",
        None => "not_configured",
    };
    let database = ctx.require_state::<DatabaseConnection>()?;
    database.ping().await.map_err(DbError::from)?;

    Ok(Json(ResourceStatus {
        visits,
        backend,
        cache: "ready",
        database: "ready",
        redis,
    }))
}

/// 配置根取编译期 crate 目录只为仓库内从任意目录启动；image 与部署经 `KXED_CONFIG_DIR` 指定配置目录。
pub(super) fn config_loader() -> ConfigLoader {
    ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR"))
}

fn internal(message: &'static str) -> AppErr {
    AppErr::internal(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugins::redis::RedisConfig;
    use kxed::plugins::seaorm::DatabaseConfig;
    use kxed::plugins::session::{CookieProtection, SessionConfig};

    #[test]
    fn local_configuration_is_self_contained_and_cookie_safe() {
        let repository = repository("local").load().unwrap();
        assert!(!repository.section::<RedisConfig>().unwrap().is_configured());
        assert_eq!(
            repository.get::<String>("database.url").unwrap(),
            "sqlite::memory:"
        );
        let session = repository.section::<SessionConfig>().unwrap();
        assert!(!session.cookie.secure);
        assert!(matches!(
            session.cookie.protection,
            CookieProtection::Signed { .. }
        ));
    }

    #[test]
    fn external_configuration_fails_closed_without_secrets() {
        let external = repository("external").load().unwrap();
        assert!(external.section::<DatabaseConfig>().is_err());
        assert!(external.section::<SessionConfig>().is_err());
    }

    #[test]
    fn production_configuration_requires_an_injected_cookie_key() {
        let production = repository("production").load().unwrap();
        assert!(production.section::<SessionConfig>().is_err());
        let injected = repository("production")
            .with_override("session.cookie.protection.key_base64", "c2Vzc2lvbi1rZXktaW5qZWN0ZWQtYnktdGhlLWRlcGxveW1lbnQtc2VjcmV0LW1hbmFnZXItNjQtYnl0ZXMhIQ==")
            .unwrap()
            .load()
            .unwrap();
        let session = injected.section::<SessionConfig>().unwrap();
        assert!(session.cookie.secure);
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
