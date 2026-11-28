#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use crate::redis::config::fred_error;
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use crate::redis::config::redis_error;
use crate::redis::RedisConfig;
use fred::error::Error;
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use fred::error::ErrorKind;
use fred::prelude::Config;
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use fred::types::config::TlsConnector;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::ExposeSecret;
use std::borrow::Cow;
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use std::sync::Arc;
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
use std::time::Duration;

/// Fred 解析 `rediss`/`valkeys` 时会同步读取系统根证书；按明文 scheme 解析，证书只在 start 时另行加载一次。
pub(crate) fn parse(url: &str) -> Result<Config, Error> {
    Config::from_url(&plain_scheme(url))
}

fn plain_scheme(url: &str) -> Cow<'_, str> {
    for (tls, plain) in [("rediss", "redis"), ("valkeys", "valkey")] {
        if let Some(rest) = url.strip_prefix(tls) {
            return Cow::Owned(format!("{plain}{rest}"));
        }
    }
    Cow::Borrowed(url)
}

fn invalid_url() -> PluginError {
    PluginError::config("redis URL could not be parsed")
}

impl RedisConfig {
    /// pool 与探测 client 共用的 Fred `Config`。根证书读盘在阻塞线程里完成，受 `startup_timeout` 约束。
    #[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
    pub(crate) async fn client_config(&self) -> PluginResult<Config> {
        let url = self.url.expose_secret();
        with_roots(url, self.startup_timeout, rustls_connector).await
    }

    #[cfg(not(any(feature = "redis-tls", feature = "redis-tls-ring")))]
    pub(crate) async fn client_config(&self) -> PluginResult<Config> {
        parse(self.url.expose_secret()).map_err(|_| invalid_url())
    }
}

/// 两个 provider 同时编入时 rustls 无法自选进程级默认值；显式传 provider，不改进程全局状态。
#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
pub(crate) fn rustls_connector() -> Result<TlsConnector, Error> {
    let loaded = fred::rustls_native_certs::load_native_certs();
    if let Some(error) = loaded.errors.last() {
        return Err(Error::new(ErrorKind::Tls, format!("{error:?}")));
    }
    let mut roots = fred::rustls::RootCertStore::empty();
    for certificate in loaded.certs {
        roots
            .add(certificate)
            .map_err(|error| Error::new(ErrorKind::Tls, error.to_string()))?;
    }
    let config = fred::rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| Error::new(ErrorKind::Tls, error.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(config.into())
}

#[cfg(feature = "redis-tls-ring")]
fn provider() -> fred::rustls::crypto::CryptoProvider {
    fred::rustls::crypto::ring::default_provider()
}

#[cfg(all(feature = "redis-tls", not(feature = "redis-tls-ring")))]
fn provider() -> fred::rustls::crypto::CryptoProvider {
    fred::rustls::crypto::aws_lc_rs::default_provider()
}

#[cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]
async fn with_roots<L>(url: &str, limit: Duration, load: L) -> PluginResult<Config>
where
    L: FnOnce() -> Result<TlsConnector, Error> + Send + 'static,
{
    let mut config = parse(url).map_err(|_| invalid_url())?;
    if !(url.starts_with("rediss") || url.starts_with("valkeys")) {
        return Ok(config);
    }
    // 超时后 start 立即按期限返回失败，不等待后台阻塞线程读完证书库
    let connector = match tokio::time::timeout(limit, tokio::task::spawn_blocking(load)).await {
        Ok(Ok(Ok(connector))) => connector,
        Ok(Ok(Err(error))) => {
            return Err(fred_error(
                "redis TLS configuration could not be loaded",
                &error,
            ))
        }
        Ok(Err(_)) => return Err(redis_error("redis TLS root certificate loading panicked")),
        Err(_) => {
            return Err(redis_error(
                "redis TLS root certificates were not loaded within startup_timeout",
            ))
        }
    };
    config.tls = Some(connector.into());
    Ok(config)
}

#[cfg(all(test, any(feature = "redis-tls", feature = "redis-tls-ring")))]
mod tests {
    use super::{parse, rustls_connector, with_roots, TlsConnector};
    use crate::redis::RedisConfig;
    use fred::prelude::ClientLike;
    use kxed_core::ConfigLoader;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn tls_schemes_parse_without_loading_roots() {
        for url in [
            "rediss://alice:secret@localhost:6380/1",
            "valkeys://localhost:6380",
            "rediss-cluster://localhost:30001?node=localhost:30002",
        ] {
            let config = parse(url).unwrap();
            assert!(config.tls.is_none(), "{url}");
        }
    }

    #[tokio::test]
    async fn a_slow_certificate_store_is_bounded_by_the_startup_timeout() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let slow = move || {
            let _ = held.recv();
            rustls_connector()
        };
        let bounded = with_roots("rediss://localhost:6380", Duration::from_millis(100), slow);
        let error = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, bounded)
            .await
            .expect("startup must not wait for a certificate store that never finishes")
            .unwrap_err()
            .to_string();
        drop(release);
        assert!(error.contains("startup_timeout"), "{error}");
    }

    #[tokio::test]
    async fn the_pool_and_the_probe_share_roots_loaded_once() {
        let loads = Arc::new(AtomicUsize::new(0));
        let counted = loads.clone();
        let load = move || {
            counted.fetch_add(1, Ordering::SeqCst);
            rustls_connector()
        };
        let url = "rediss://localhost:6380";
        let settings = ConfigLoader::testing()
            .with_override("redis.url", url)
            .unwrap()
            .with_override("redis.pool_size", 3)
            .unwrap()
            .load()
            .unwrap()
            .config::<RedisConfig>()
            .unwrap();
        let client = with_roots(url, Duration::from_secs(10), load)
            .await
            .unwrap();
        let pool = settings.build_pool(client.clone()).unwrap();
        let probe = settings.build_probe(client).unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert!(probe.client_config().uses_rustls());
        assert!(pool
            .clients()
            .iter()
            .all(|client| client.client_config().uses_rustls()));
    }

    #[tokio::test]
    async fn plain_urls_never_load_roots() {
        let load = || -> Result<TlsConnector, fred::error::Error> {
            panic!("a plain URL must not load TLS roots")
        };
        let config = with_roots("redis://localhost:6379", Duration::from_secs(1), load)
            .await
            .unwrap();
        assert!(config.tls.is_none());
    }
}
