pub(crate) use crate::announce;
pub(crate) mod class;
pub(crate) mod failure;
pub(crate) mod rotation;
pub(crate) mod stack;

use self::stack::SessionTemplate;
use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::CookieKeys;
use crate::session::metrics::EvictionCounters;
use crate::session::{SessionBackend, SessionConfig, SessionMetrics, SessionRecords};
use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};

pub(crate) type HttpTransform =
    Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

pub(crate) struct InstalledStore {
    pub(crate) transform: HttpTransform,
    pub(crate) handle: crate::session::SessionReader,
    pub(crate) metrics: SessionMetrics,
}

pub(crate) fn build_transform(
    backend: impl SessionBackend,
    config: &SessionConfig,
    base_cookie: CookieSpec,
    keys: Option<CookieKeys>,
    evicted: EvictionCounters,
) -> PluginResult<InstalledStore> {
    let metrics = SessionMetrics::new(evicted);
    let store = SessionRecords::configured(backend, config.record_limits(), metrics.clone());
    let handle = crate::session::SessionReader::new(store.clone());
    let leases = crate::session::lock::Leases::of(&store);
    let expiry = config
        .expiry
        .into_tower()
        .map_err(|error| PluginError::message(error.to_string()))?;
    let template = SessionTemplate {
        store,
        expiry,
        always_save: config.always_save,
        base_cookie,
        keys,
        leases,
    };
    let transform: HttpTransform = Box::new(move |graphs| stack::around(graphs, template));
    Ok(InstalledStore {
        transform,
        handle,
        metrics,
    })
}
