use crate::store::BoundedStore;
use crate::{CookieProtection, SessionConfig, SessionMetrics};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};
use kxed_core::ExposeSecret;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use tower_sessions::cookie::Key;
use tower_sessions::{SessionManagerLayer, SessionStore};
use zeroize::Zeroizing;

pub(crate) type HttpTransform =
    Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

pub(crate) struct InstalledStore {
    pub(crate) transform: HttpTransform,
    pub(crate) handle: crate::SessionStoreHandle,
    pub(crate) metrics: SessionMetrics,
}

pub(crate) fn build_transform<Store>(
    store: Store,
    config: &SessionConfig,
    evicted: Arc<AtomicU64>,
) -> PluginResult<InstalledStore>
where
    Store: SessionStore,
{
    let metrics = SessionMetrics::new(evicted);
    let store = BoundedStore::new(store, config.max_record_bytes, metrics.clone());
    let handle = crate::SessionStoreHandle::new(store.clone());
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

    let transform: HttpTransform = match &config.cookie.protection {
        CookieProtection::Plaintext => Box::new(move |graphs| graphs.layer_all(layer)),
        CookieProtection::Signed { key_base64 } => {
            let layer = layer.with_signed(decode_key(key_base64)?);
            Box::new(move |graphs| graphs.layer_all(layer))
        }
        CookieProtection::Private { key_base64 } => {
            let layer = layer.with_private(decode_key(key_base64)?);
            Box::new(move |graphs| graphs.layer_all(layer))
        }
    };
    Ok(InstalledStore {
        transform,
        handle,
        metrics,
    })
}

fn decode_key(secret: &kxed_core::SecretString) -> PluginResult<Key> {
    let bytes = STANDARD
        .decode(secret.expose_secret())
        .map(Zeroizing::new)
        .map_err(|_| session_key_error())?;
    Key::try_from(bytes.as_slice()).map_err(|_| session_key_error())
}

fn session_key_error() -> PluginError {
    PluginError::message("session cookie protection key must be valid base64 for at least 64 bytes")
}
