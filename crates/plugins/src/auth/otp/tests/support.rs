use crate::cache::CachePlugin;
use crate::auth::otp::{
    OtpError, OtpPlugin, OtpRecord, OtpService, OtpStore, OtpStoreDecision, OtpStoreFuture,
    OtpStoreMutation,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) async fn boot_with_cache() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .expect("cache and otp plugins should boot")
}

pub(super) async fn boot_with_config(otp_section: serde_json::Value) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("otp", otp_section)
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .expect("cache and otp plugins with custom config should boot")
}

pub(super) fn otp_service(running: &RunningPluginHarness) -> Arc<OtpService> {
    running
        .require_state::<OtpService>()
        .expect("otp service should be registered")
}

/// 测试用自定义内存存储，演示业务可替换 `CacheOtpStore` 而不依赖 `CachePlugin`。
#[derive(Clone, Default)]
pub(super) struct AuditMemoryStore {
    records: Arc<Mutex<HashMap<String, OtpRecord>>>,
    history: Arc<Mutex<Vec<String>>>,
}

impl AuditMemoryStore {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn snapshot_records(&self) -> HashMap<String, OtpRecord> {
        self.records.lock().unwrap().clone()
    }

    pub(super) fn recorded_operations(&self) -> Vec<String> {
        self.history.lock().unwrap().clone()
    }
}

impl OtpStore for AuditMemoryStore {
    fn load<'a>(
        &'a self,
        storage_key: &'a str,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>> {
        Box::pin(async move {
            self.history
                .lock()
                .unwrap()
                .push(format!("load:{storage_key}"));
            Ok(self.records.lock().unwrap().get(storage_key).cloned())
        })
    }

    fn save<'a>(
        &'a self,
        storage_key: &'a str,
        record: OtpRecord,
        _ttl: Duration,
    ) -> OtpStoreFuture<'a, Result<(), OtpError>> {
        Box::pin(async move {
            self.history
                .lock()
                .unwrap()
                .push(format!("save:{storage_key}"));
            self.records
                .lock()
                .unwrap()
                .insert(storage_key.to_owned(), record);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, storage_key: &'a str) -> OtpStoreFuture<'a, Result<(), OtpError>> {
        Box::pin(async move {
            self.history
                .lock()
                .unwrap()
                .push(format!("delete:{storage_key}"));
            self.records.lock().unwrap().remove(storage_key);
            Ok(())
        })
    }

    fn transact<'a>(
        &'a self,
        storage_key: &'a str,
        decide: Box<dyn FnOnce(Option<OtpRecord>) -> OtpStoreDecision + Send + 'a>,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>> {
        Box::pin(async move {
            let mut map = self.records.lock().unwrap();
            let current = map.get(storage_key).cloned();
            let decision = decide(current);
            match decision.mutation {
                OtpStoreMutation::Keep => {
                    self.history
                        .lock()
                        .unwrap()
                        .push("transact:keep".to_owned());
                }
                OtpStoreMutation::Save { record, .. } => {
                    self.history
                        .lock()
                        .unwrap()
                        .push("transact:save".to_owned());
                    map.insert(storage_key.to_owned(), record);
                }
                OtpStoreMutation::Delete => {
                    self.history
                        .lock()
                        .unwrap()
                        .push("transact:delete".to_owned());
                    map.remove(storage_key);
                }
            }
            decision.outcome
        })
    }
}
