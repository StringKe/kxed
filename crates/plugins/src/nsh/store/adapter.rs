use super::NshStore;
use crate::delivery::{
    BundleRelease, DeliveryError, DeliveryStore, DeliveryStoreFuture, PackRelease, RevocationList,
    RuntimeRelease,
};
use bytes::Bytes;
use std::sync::Arc;

/// 将外部自定义的 [`NshStore`] 适配为 [`DeliveryStore`]，供 [`crate::nsh::NshHandle`] 复用 `DeliveryHandle`。
pub(crate) struct NshToDeliveryStoreAdapter(pub Arc<dyn NshStore>);

impl DeliveryStore for NshToDeliveryStoreAdapter {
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
