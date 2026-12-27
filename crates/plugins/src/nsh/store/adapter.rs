use super::{NshStore, NshStoreFuture};
use crate::delivery::{
    BundleRelease, DeliveryError, DeliveryStore, DeliveryStoreFuture, PackRelease, RevocationList,
    RuntimeRelease,
};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use bytes::Bytes;
use std::sync::Arc;

/// 将外部自定义的 [`NshStore`] 适配为 [`DeliveryStore`]，供 [`crate::nsh::NshHandle`] 复用 `DeliveryHandle`。
pub(crate) struct NshToDeliveryStoreAdapter(pub Arc<dyn NshStore>);

impl DeliveryStore for NshToDeliveryStoreAdapter {
    fn is_process_local(&self) -> bool {
        self.0.is_process_local()
    }

    fn put_bundle(&self, record: BundleRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_package(record.into())
                .await
                .map_err(DeliveryError::from)
        })
    }

    fn latest_bundle<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<BundleRelease>> {
        Box::pin(async move {
            self.0
                .latest_package(app_id, channel)
                .await
                .map(|opt| opt.map(BundleRelease::from))
                .map_err(DeliveryError::from)
        })
    }

    fn list_bundles<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<BundleRelease>> {
        Box::pin(async move {
            self.0
                .list_packages(app_id, channel, limit)
                .await
                .map(|rows| rows.into_iter().map(BundleRelease::from).collect())
                .map_err(DeliveryError::from)
        })
    }

    fn put_runtime_release(&self, release: RuntimeRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_app_release(release.into())
                .await
                .map_err(DeliveryError::from)
        })
    }

    fn latest_runtime_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RuntimeRelease>> {
        Box::pin(async move {
            self.0
                .latest_app_release(app_id, channel)
                .await
                .map(|opt| opt.map(RuntimeRelease::from))
                .map_err(DeliveryError::from)
        })
    }

    fn put_pack(&self, _pack: PackRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            Err(DeliveryError::Store(
                "custom NshStore does not support packs; implement DeliveryStore directly"
                    .to_owned(),
            ))
        })
    }

    fn latest_pack<'a>(
        &'a self,
        _app_id: &'a str,
        _channel: &'a str,
        _pack_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<PackRelease>> {
        Box::pin(async move { Ok(None) })
    }

    fn list_packs<'a>(
        &'a self,
        _app_id: &'a str,
        _channel: &'a str,
        _pack_id: &'a str,
        _limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<PackRelease>> {
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn list_pack_ids<'a>(
        &'a self,
        _app_id: &'a str,
        _channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn put_revocation_list(&self, list: RevocationList) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_revocation_list(list.into())
                .await
                .map_err(DeliveryError::from)
        })
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RevocationList>> {
        Box::pin(async move {
            self.0
                .latest_revocation_list(app_id)
                .await
                .map(|opt| opt.map(RevocationList::from))
                .map_err(DeliveryError::from)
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
            self.0
                .put_asset_blob(app_id, channel, file_name, bytes.to_vec())
                .await
                .map_err(DeliveryError::from)
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<Bytes>> {
        Box::pin(async move {
            self.0
                .get_asset_blob(app_id, channel, file_name)
                .await
                .map(|opt| opt.map(Bytes::from))
                .map_err(DeliveryError::from)
        })
    }

    fn put_pack_blob<'a>(
        &'a self,
        _app_id: &'a str,
        _channel: &'a str,
        _pack_id: &'a str,
        _file_name: &'a str,
        _bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()> {
        Box::pin(async move {
            Err(DeliveryError::Store(
                "custom NshStore does not support pack blobs; implement DeliveryStore directly"
                    .to_owned(),
            ))
        })
    }

    fn get_pack_blob_with_sha256<'a>(
        &'a self,
        _app_id: &'a str,
        _channel: &'a str,
        _pack_id: &'a str,
        _file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>> {
        Box::pin(async move { Ok(None) })
    }
}

struct DeliveryToNshStoreAdapter {
    inner: Arc<dyn DeliveryStore>,
}

pub(in crate::nsh) fn wrap_delivery_store(inner: Arc<dyn DeliveryStore>) -> Arc<dyn NshStore> {
    Arc::new(DeliveryToNshStoreAdapter { inner })
}

macro_rules! delegate_delivery {
    ($store:ty) => {
        impl NshStore for $store {
            fn is_process_local(&self) -> bool {
                self.inner.is_process_local()
            }

            fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()> {
                Box::pin(async move {
                    self.inner
                        .put_bundle(record.into())
                        .await
                        .map_err(NshError::from)
                })
            }

            fn latest_package<'a>(
                &'a self,
                app_id: &'a str,
                channel: &'a str,
            ) -> NshStoreFuture<'a, Option<NshPackageRecord>> {
                Box::pin(async move {
                    Ok(self
                        .inner
                        .latest_bundle(app_id, channel)
                        .await?
                        .map(NshPackageRecord::from))
                })
            }

            fn list_packages<'a>(
                &'a self,
                app_id: &'a str,
                channel: &'a str,
                limit: usize,
            ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
                Box::pin(async move {
                    let rows = self.inner.list_bundles(app_id, channel, limit).await?;
                    Ok(rows.into_iter().map(NshPackageRecord::from).collect())
                })
            }

            fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()> {
                Box::pin(async move {
                    self.inner
                        .put_runtime_release(release.into())
                        .await
                        .map_err(NshError::from)
                })
            }

            fn latest_app_release<'a>(
                &'a self,
                app_id: &'a str,
                channel: &'a str,
            ) -> NshStoreFuture<'a, Option<NshAppRelease>> {
                Box::pin(async move {
                    Ok(self
                        .inner
                        .latest_runtime_release(app_id, channel)
                        .await?
                        .map(NshAppRelease::from))
                })
            }

            fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()> {
                Box::pin(async move {
                    self.inner
                        .put_revocation_list(list.into())
                        .await
                        .map_err(NshError::from)
                })
            }

            fn latest_revocation_list<'a>(
                &'a self,
                app_id: &'a str,
            ) -> NshStoreFuture<'a, Option<NshRevocationList>> {
                Box::pin(async move {
                    Ok(self
                        .inner
                        .latest_revocation_list(app_id)
                        .await?
                        .map(NshRevocationList::from))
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
                    self.inner
                        .put_asset_blob(app_id, channel, file_name, Bytes::from(bytes))
                        .await
                        .map_err(NshError::from)
                })
            }

            fn get_asset_blob<'a>(
                &'a self,
                app_id: &'a str,
                channel: &'a str,
                file_name: &'a str,
            ) -> NshStoreFuture<'a, Option<Vec<u8>>> {
                Box::pin(async move {
                    Ok(self
                        .inner
                        .get_asset_blob(app_id, channel, file_name)
                        .await?
                        .map(|b| b.to_vec()))
                })
            }
        }
    };
}

delegate_delivery!(super::MemoryNshStore);
#[cfg(feature = "nsh-sql")]
delegate_delivery!(super::SqlNshStore);
delegate_delivery!(DeliveryToNshStoreAdapter);
