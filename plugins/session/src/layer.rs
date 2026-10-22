use crate::cookie_keys::{CookieKeys, Reissuer};
use crate::metrics::EvictionCounters;
use crate::rotation::{self, Protection, RotatedCookie};
use crate::{SessionBackend, SessionConfig, SessionMetrics, SessionRecords};
use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};
use tower_sessions::SessionManagerLayer;

pub(crate) type HttpTransform =
    Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

pub(crate) struct InstalledStore {
    pub(crate) transform: HttpTransform,
    pub(crate) handle: crate::SessionReader,
    pub(crate) metrics: SessionMetrics,
}

/// `keys` 是 [`crate::cookie_keys::resolve`] 的结果，明文模式为 `None`。
pub(crate) fn build_transform(
    backend: impl SessionBackend,
    config: &SessionConfig,
    keys: Option<CookieKeys>,
    evicted: EvictionCounters,
) -> PluginResult<InstalledStore> {
    let metrics = SessionMetrics::new(evicted);
    let store = SessionRecords::configured(backend, config.record_limits(), metrics.clone());
    let handle = crate::SessionReader::new(store.clone());
    if crate::lock::requested() && !store.supports_lease() {
        return Err(PluginError::message(format!(
            "session_block needs a session backend with leases, but {} does not implement SessionBackend::try_lease; use the memory, redis or database backend or implement the lease methods",
            store.backend_kind()
        )));
    }
    let leases = store
        .supports_lease()
        .then(|| crate::lock::Leases(store.clone()));
    let mut layer = SessionManagerLayer::new(store)
        .with_name(config.cookie.name.clone())
        .with_path(config.cookie.path.clone())
        .with_same_site(config.cookie.same_site.into_tower())
        .with_secure(config.cookie.secure)
        .with_http_only(config.cookie.http_only)
        .with_expiry(
            config
                .expiry
                .into_tower()
                .map_err(|error| PluginError::message(error.to_string()))?,
        )
        .with_always_save(config.always_save);
    if let Some(domain) = &config.cookie.domain {
        layer = layer.with_domain(domain.clone());
    }

    let rotated = |protection| RotatedCookie::new(config, protection);
    let transform: HttpTransform = match keys {
        None => {
            let cookie = rotated(Protection::Plaintext);
            Box::new(move |graphs| rotation::around(graphs, layer, cookie, None, leases))
        }
        Some(keys) if keys.private => {
            let key = keys.current.clone();
            let cookie = rotated(Protection::Private(key.clone()));
            let layer = layer.with_private(key);
            let reissuer = Reissuer::new(&config.cookie.name, keys);
            Box::new(move |graphs| rotation::around(graphs, layer, cookie, reissuer, leases))
        }
        Some(keys) => {
            let key = keys.current.clone();
            let cookie = rotated(Protection::Signed(key.clone()));
            let layer = layer.with_signed(key);
            let reissuer = Reissuer::new(&config.cookie.name, keys);
            Box::new(move |graphs| rotation::around(graphs, layer, cookie, reissuer, leases))
        }
    };
    Ok(InstalledStore {
        transform,
        handle,
        metrics,
    })
}
