use super::{NshStore, NshStoreFuture};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use std::collections::HashMap;
use std::sync::RwLock;

#[derive(Default)]
struct State {
    packages: HashMap<(String, String), Vec<NshPackageRecord>>,
    app_releases: HashMap<(String, String), Vec<NshAppRelease>>,
    revocations: HashMap<String, NshRevocationList>,
    blobs: HashMap<(String, String, String), Vec<u8>>,
}

/// 零依赖内存 [`NshStore`] 实现，适用于单测与本地开发。
#[derive(Default)]
pub struct MemoryNshStore {
    state: RwLock<State>,
}

impl MemoryNshStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl NshStore for MemoryNshStore {
    fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self
                .state
                .write()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            let list = state
                .packages
                .entry((record.app_id.clone(), record.channel.clone()))
                .or_default();
            if let Some(latest) = list.iter().map(|p| p.build).max() {
                if record.build <= latest {
                    return Err(NshError::RollbackRejected {
                        app_id: record.app_id,
                        channel: record.channel,
                        attempted: record.build,
                        latest,
                    });
                }
            }
            list.push(record);
            list.sort_by_key(|a| std::cmp::Reverse(a.build));
            Ok(())
        })
    }

    fn latest_package<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshPackageRecord>> {
        Box::pin(async move {
            let state = self
                .state
                .read()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            Ok(state
                .packages
                .get(&(app_id.to_owned(), channel.to_owned()))
                .and_then(|v| v.first().cloned()))
        })
    }

    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
        Box::pin(async move {
            let state = self
                .state
                .read()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            Ok(state
                .packages
                .get(&(app_id.to_owned(), channel.to_owned()))
                .map(|v| v.iter().take(limit).cloned().collect())
                .unwrap_or_default())
        })
    }

    fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self
                .state
                .write()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            let list = state
                .app_releases
                .entry((release.app_id.clone(), release.channel.clone()))
                .or_default();
            if let Some(latest) = list.iter().map(|r| r.build).max() {
                if release.build <= latest {
                    return Err(NshError::RollbackRejected {
                        app_id: release.app_id,
                        channel: release.channel,
                        attempted: release.build,
                        latest,
                    });
                }
            }
            list.push(release);
            list.sort_by_key(|a| std::cmp::Reverse(a.build));
            Ok(())
        })
    }

    fn latest_app_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshAppRelease>> {
        Box::pin(async move {
            let state = self
                .state
                .read()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            Ok(state
                .app_releases
                .get(&(app_id.to_owned(), channel.to_owned()))
                .and_then(|v| v.first().cloned()))
        })
    }

    fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self
                .state
                .write()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            if let Some(existing) = state.revocations.get(&list.app_id) {
                if list.sequence <= existing.sequence {
                    return Err(NshError::RevocationSequenceRejected {
                        app_id: list.app_id,
                        attempted: list.sequence,
                        latest: existing.sequence,
                    });
                }
            }
            state.revocations.insert(list.app_id.clone(), list);
            Ok(())
        })
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> NshStoreFuture<'a, Option<NshRevocationList>> {
        Box::pin(async move {
            let state = self
                .state
                .read()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            Ok(state.revocations.get(app_id).cloned())
        })
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Vec<u8>,
    ) -> NshStoreFuture<'a, ()> {
        Box::pin(async move {
            let mut state = self
                .state
                .write()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            state.blobs.insert(
                (app_id.to_owned(), channel.to_owned(), file_name.to_owned()),
                bytes,
            );
            Ok(())
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> NshStoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let state = self
                .state
                .read()
                .map_err(|_| NshError::Store("memory nsh store lock poisoned".to_owned()))?;
            Ok(state
                .blobs
                .get(&(app_id.to_owned(), channel.to_owned(), file_name.to_owned()))
                .cloned())
        })
    }
}
