use crate::layer::{build_transform, InstalledStore};
use crate::SessionBackend;
use crate::{SessionConfig, SessionStoreLocality, SessionStoreScope};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginStart,
};
use kxed_core::ProcessTopology;

type StoreInstaller =
    Box<dyn FnOnce(&SessionConfig) -> kxed_core::plugin::PluginResult<InstalledStore> + Send>;

enum StoreSource {
    Provided {
        installer: Option<StoreInstaller>,
        locality: SessionStoreLocality,
    },
    #[cfg(feature = "redis")]
    Redis,
}

impl StoreSource {
    fn locality(&self) -> SessionStoreLocality {
        match self {
            Self::Provided { locality, .. } => *locality,
            #[cfg(feature = "redis")]
            Self::Redis => SessionStoreLocality::Shared,
        }
    }
}

pub struct SessionCapability;

impl PluginCapability for SessionCapability {}

pub struct SessionPlugin {
    source: StoreSource,
}

impl SessionPlugin {
    #[cfg(feature = "memory-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "memory-store")))]
    pub fn new() -> Self {
        let install: StoreInstaller = Box::new(|config| {
            config
                .validate_memory_budget()
                .map_err(|error| kxed_core::plugin::PluginError::message(error.to_string()))?;
            let store = crate::MokaStore::new(
                config.memory.max_capacity,
                config.memory.anonymous_max_capacity,
            );
            let evicted = store.eviction_counters();
            build_transform(store, config, evicted)
        });
        Self {
            source: StoreSource::Provided {
                installer: Some(install),
                locality: SessionStoreLocality::ProcessLocal,
            },
        }
    }

    pub fn with_backend(backend: impl SessionBackend) -> Self {
        let install: StoreInstaller =
            Box::new(move |config| build_transform(backend, config, Default::default()));
        Self {
            source: StoreSource::Provided {
                installer: Some(install),
                locality: SessionStoreLocality::CallerDefined,
            },
        }
    }

    #[cfg(feature = "redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
    pub fn redis() -> Self {
        Self {
            source: StoreSource::Redis,
        }
    }
}

#[cfg(feature = "memory-store")]
impl Default for SessionPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SessionPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<SessionCapability>();
        #[cfg(feature = "redis")]
        if matches!(self.source, StoreSource::Redis) {
            dependencies.require_capability::<kxed_plugin_redis::RedisCapability>();
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<SessionConfig>()?;
            let topology = ctx.require_state::<ProcessTopology>()?;
            let locality = self.source.locality();
            let installed = match &mut self.source {
                StoreSource::Provided { installer, .. } => installer.take().ok_or_else(|| {
                    kxed_core::plugin::PluginError::message(
                        "session store installer was already consumed",
                    )
                })?(config.as_ref())?,
                #[cfg(feature = "redis")]
                StoreSource::Redis => redis_transform(&ctx, config.as_ref())?,
            };
            ctx.provide(installed.handle)?;
            ctx.provide(installed.metrics)?;
            ctx.provide(SessionStoreScope::evaluate(
                &topology,
                locality,
                config.as_ref(),
            ))?;
            ctx.http_transform(HttpStage::Session, installed.transform)
        })
    }
}

#[cfg(feature = "redis")]
fn redis_transform(
    ctx: &PluginStart,
    config: &SessionConfig,
) -> kxed_core::plugin::PluginResult<InstalledStore> {
    let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
    let store = crate::RedisStore::new(pool.as_ref().clone());
    build_transform(store, config, Default::default())
}
