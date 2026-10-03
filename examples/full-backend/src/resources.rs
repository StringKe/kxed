use kxed::axum::http::StatusCode;
use kxed::plugins::cache::{CacheKey, CachePlugin, CacheValue, LocalCache};
use kxed::plugins::redis::{RedisPlugin, RedisPool};
use kxed::plugins::seaorm::{DatabaseConnection, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::tower_sessions::{session, session_store};
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static CACHE_PROBES: AtomicU64 = AtomicU64::new(0);

#[derive(kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde", deny_unknown_fields)]
struct ResourcesConfig {
    mode: ResourceMode,
}

#[derive(Clone, Copy, kxed::serde::Deserialize, PartialEq, Eq)]
#[serde(crate = "kxed::serde", rename_all = "snake_case")]
pub(super) enum ResourceMode {
    Local,
    External,
}

impl ResourceMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::External => "external",
        }
    }
}

impl ConfigSection for ResourcesConfig {
    const NAMESPACE: &'static str = "resources";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({ "mode": "local" })
    }
}

#[derive(kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
struct ResourceStatus {
    mode: &'static str,
    visits: u64,
    cache: &'static str,
    database: &'static str,
    redis: &'static str,
}

pub(super) fn load_runtime() -> kxed::Result<RuntimeConfig> {
    super::access::runtime(|| Ok(config_loader()))
}

pub(super) fn mode(repository: &ConfigRepository) -> Result<ResourceMode, kxed::ConfigError> {
    Ok(repository.section::<ResourcesConfig>()?.mode)
}

pub(super) fn install(app: App, mode: ResourceMode) -> App {
    let app = app
        .routes(|router| {
            router.route("/plugins", get(status));
        })
        .plugin(SecurityPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(SeaOrmPlugin::new());
    match mode {
        ResourceMode::Local => app.plugin(SessionPlugin::new()),
        ResourceMode::External => app
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::redis()),
    }
}

async fn status(session: Session, ctx: AppCtx) -> Result<Json<ResourceStatus>, AppErr> {
    let resources = ctx
        .config::<ResourcesConfig>()
        .map_err(|error| logged("resource configuration unavailable", error))?;
    let visits = session
        .get::<u64>("visits")
        .await
        .map_err(|error| session_error("session read failed", error))?
        .unwrap_or_default()
        .saturating_add(1);
    session
        .insert("visits", visits)
        .await
        .map_err(|error| session_error("session write failed", error))?;

    let cache = ctx
        .state::<LocalCache>()
        .ok_or_else(|| internal("cache unavailable"))?;
    // 每个请求独占一个 key：并发探测共享固定 key 时会读到彼此的写入。
    let probe = CACHE_PROBES.fetch_add(1, Ordering::Relaxed);
    let key: CacheKey = Arc::from(format!("full-backend:resource-check:{probe}"));
    let value: CacheValue = Arc::from(probe.to_le_bytes().as_slice());
    cache.insert(key.clone(), value.clone()).await;
    let cached = cache.get(&key).await.is_some_and(|cached| cached == value);
    cache.invalidate(&key).await;
    if !cached {
        return Err(internal("cache verification failed"));
    }

    let redis = match resources.mode {
        ResourceMode::Local => "not_configured",
        ResourceMode::External => {
            ctx.state::<RedisPool>()
                .ok_or_else(|| internal("Redis pool unavailable"))?;
            "ready"
        }
    };
    let database = ctx
        .state::<DatabaseConnection>()
        .ok_or_else(|| internal("database unavailable"))?;
    database
        .ping()
        .await
        .map_err(|error| unavailable("database ping failed", error))?;

    Ok(Json(ResourceStatus {
        mode: resources.mode.as_str(),
        visits,
        cache: "ready",
        database: "ready",
        redis,
    }))
}

pub(super) fn config_loader() -> ConfigLoader {
    ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR"))
}

fn internal(message: &'static str) -> AppErr {
    AppErr::message(message)
}

/// 对外只给通用文本，底层错误写日志，否则运维区分不了连接、权限与数据错误。
fn logged(message: &'static str, error: impl std::fmt::Display) -> AppErr {
    tracing::error!(error = %error, "{message}");
    AppErr::message(message)
}

/// 数据源暂时不可用与 Task 接口同口径：503 由 `AppErr` 带上 Retry-After，客户端退避后重试。
fn unavailable(message: &'static str, error: impl std::fmt::Display) -> AppErr {
    tracing::error!(error = %error, "{message}");
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message)
}

/// 只有 backend 故障（含超时）是暂时的；编解码失败是数据问题，重试不会好转。
fn session_error(message: &'static str, error: session::Error) -> AppErr {
    match error {
        session::Error::Store(session_store::Error::Backend(_)) => unavailable(message, error),
        _ => logged(message, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugins::redis::RedisConfig;
    use kxed::plugins::seaorm::DatabaseConfig;
    use kxed::plugins::session::{CookieProtection, SessionConfig};

    #[test]
    fn only_session_backend_failures_are_retryable_503s() {
        let backend = session::Error::Store(session_store::Error::Backend("down".into()));
        let error = session_error("session read failed", backend);
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
        let decode = session::Error::Store(session_store::Error::Decode("bad".into()));
        let error = session_error("session read failed", decode);
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn local_configuration_is_self_contained_and_cookie_safe() {
        let repository = repository("local").load().unwrap();
        assert!(mode(&repository).unwrap() == ResourceMode::Local);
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
        assert!(mode(&external).unwrap() == ResourceMode::External);
        assert!(external.section::<DatabaseConfig>().is_err());
        assert!(external.section::<RedisConfig>().is_err());
        assert!(external.section::<SessionConfig>().is_err());
    }

    #[test]
    fn production_configuration_requires_an_injected_cookie_key() {
        let production = repository("production").load().unwrap();
        assert!(production.section::<SessionConfig>().is_err());
        let injected = repository("production")
            .with_override("session.cookie.protection.key_base64", "c2Vzc2lvbi1rZXktaW5qZWN0ZWQtYnktdGhlLWRlcGxveW1lbnQtc2VjcmV0LW1hbmFnZXItNjQtYnl0ZXM=")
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
