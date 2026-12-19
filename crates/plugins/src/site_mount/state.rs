use crate::object_store::ObjectStoreClient;
use crate::site_mount::{SiteMountHtmlHook, SiteMountManifest, SiteMountRegistry};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) struct SiteMountState {
    pub(crate) registry: SiteMountRegistry,
    pub(crate) stores: Arc<ObjectStoreClient>,
    pub(crate) cache_dir: PathBuf,
    pub(crate) manifests: Mutex<HashMap<String, Arc<SiteMountManifest>>>,
    pub(crate) fetch_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub(crate) html_hook: Option<Arc<dyn SiteMountHtmlHook>>,
}

impl SiteMountState {
    pub(crate) fn new(
        registry: SiteMountRegistry,
        stores: Arc<ObjectStoreClient>,
        cache_dir: PathBuf,
        html_hook: Option<Arc<dyn SiteMountHtmlHook>>,
    ) -> Self {
        Self {
            registry,
            stores,
            cache_dir,
            manifests: Mutex::new(HashMap::new()),
            fetch_locks: Mutex::new(HashMap::new()),
            html_hook,
        }
    }

    pub(crate) fn fetch_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.fetch_locks.lock();
        locks
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }
}
