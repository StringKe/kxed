use super::{DeliveryStore, DeliveryStoreFuture};
use crate::delivery::crypto::sha256_hex;
use crate::delivery::{BundleRelease, DeliveryError, PackRelease, RevocationList, RuntimeRelease};
use bytes::Bytes;
use parking_lot::RwLock;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone)]
struct StoredBlob {
    bytes: Bytes,
    sha256: String,
}

#[derive(Default)]
struct State {
    bundles: HashMap<(String, String), Vec<BundleRelease>>,
    runtimes: HashMap<(String, String), Vec<RuntimeRelease>>,
    packs: HashMap<(String, String, String), Vec<PackRelease>>,
    revocations: HashMap<String, RevocationList>,
    blobs: HashMap<(String, String, String), StoredBlob>,
    pack_blobs: HashMap<(String, String, String, String), StoredBlob>,
}

/// 零依赖内存 [`DeliveryStore`] 实现，采用 `Bytes` 引用计数零拷贝与预计算 SHA-256 避免热路径锁竞争与重哈希。
#[derive(Default)]
pub struct MemoryDeliveryStore {
    state: RwLock<State>,
}

impl MemoryDeliveryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DeliveryStore for MemoryDeliveryStore {
    fn put_bundle(&self, record: BundleRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self.state.write();
            let list = state
                .bundles
                .entry((record.app_id.clone(), record.channel.clone()))
                .or_default();
            if let Some(latest) = list.iter().map(|p| p.build).max() {
                if record.build <= latest {
                    return Err(DeliveryError::RollbackRejected {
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

    fn latest_bundle<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<BundleRelease>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .bundles
                .get(&(app_id.to_owned(), channel.to_owned()))
                .and_then(|v| v.first().cloned()))
        })
    }

    fn list_bundles<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<BundleRelease>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .bundles
                .get(&(app_id.to_owned(), channel.to_owned()))
                .map(|v| v.iter().take(limit).cloned().collect())
                .unwrap_or_default())
        })
    }

    fn put_runtime_release(&self, release: RuntimeRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self.state.write();
            let list = state
                .runtimes
                .entry((release.app_id.clone(), release.channel.clone()))
                .or_default();
            if let Some(latest) = list.iter().map(|r| r.build).max() {
                if release.build <= latest {
                    return Err(DeliveryError::RollbackRejected {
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

    fn latest_runtime_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RuntimeRelease>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .runtimes
                .get(&(app_id.to_owned(), channel.to_owned()))
                .and_then(|v| v.first().cloned()))
        })
    }

    fn put_pack(&self, pack: PackRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self.state.write();
            let list = state
                .packs
                .entry((
                    pack.app_id.clone(),
                    pack.channel.clone(),
                    pack.pack_id.clone(),
                ))
                .or_default();
            if let Some(latest) = list.iter().map(|p| p.build).max() {
                if pack.build <= latest {
                    return Err(DeliveryError::RollbackRejected {
                        app_id: pack.app_id,
                        channel: format!("{}/packs/{}", pack.channel, pack.pack_id),
                        attempted: pack.build,
                        latest,
                    });
                }
            }
            list.push(pack);
            list.sort_by_key(|a| std::cmp::Reverse(a.build));
            Ok(())
        })
    }

    fn latest_pack<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<PackRelease>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .packs
                .get(&(app_id.to_owned(), channel.to_owned(), pack_id.to_owned()))
                .and_then(|v| v.first().cloned()))
        })
    }

    fn list_packs<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<PackRelease>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .packs
                .get(&(app_id.to_owned(), channel.to_owned(), pack_id.to_owned()))
                .map(|v| v.iter().take(limit).cloned().collect())
                .unwrap_or_default())
        })
    }

    fn list_pack_ids<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Vec<String>> {
        Box::pin(async move {
            let state = self.state.read();
            let mut ids = BTreeSet::new();
            for (a, c, pack_id) in state.packs.keys() {
                if a == app_id && c == channel {
                    ids.insert(pack_id.clone());
                }
            }
            Ok(ids.into_iter().collect())
        })
    }

    fn put_revocation_list(&self, list: RevocationList) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            let mut state = self.state.write();
            if let Some(existing) = state.revocations.get(&list.app_id) {
                if list.sequence <= existing.sequence {
                    return Err(DeliveryError::RevocationSequenceRejected {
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
    ) -> DeliveryStoreFuture<'a, Option<RevocationList>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state.revocations.get(app_id).cloned())
        })
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()> {
        Box::pin(async move {
            // 在锁外计算摘要，减少写锁持有时间。
            let sha256 = sha256_hex(&bytes);
            let mut state = self.state.write();
            state.blobs.insert(
                (app_id.to_owned(), channel.to_owned(), file_name.to_owned()),
                StoredBlob { bytes, sha256 },
            );
            Ok(())
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<Bytes>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .blobs
                .get(&(app_id.to_owned(), channel.to_owned(), file_name.to_owned()))
                .map(|blob| blob.bytes.clone()))
        })
    }

    fn get_asset_blob_with_sha256<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .blobs
                .get(&(app_id.to_owned(), channel.to_owned(), file_name.to_owned()))
                .map(|blob| (blob.bytes.clone(), blob.sha256.clone())))
        })
    }

    fn put_pack_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()> {
        Box::pin(async move {
            let sha256 = sha256_hex(&bytes);
            let mut state = self.state.write();
            state.pack_blobs.insert(
                (
                    app_id.to_owned(),
                    channel.to_owned(),
                    pack_id.to_owned(),
                    file_name.to_owned(),
                ),
                StoredBlob { bytes, sha256 },
            );
            Ok(())
        })
    }

    fn get_pack_blob_with_sha256<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>> {
        Box::pin(async move {
            let state = self.state.read();
            Ok(state
                .pack_blobs
                .get(&(
                    app_id.to_owned(),
                    channel.to_owned(),
                    pack_id.to_owned(),
                    file_name.to_owned(),
                ))
                .map(|blob| (blob.bytes.clone(), blob.sha256.clone())))
        })
    }
}
