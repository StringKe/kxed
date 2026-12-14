use super::{NshStore, NshStoreFuture};
use crate::delivery::{DeliveryStore, MemoryDeliveryStore};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use bytes::Bytes;

/// 零依赖内存 [`NshStore`] 实现（委托 [`MemoryDeliveryStore`]），适用于单测与本地开发。
#[derive(Default)]
pub struct MemoryNshStore {
    inner: MemoryDeliveryStore,
}

impl MemoryNshStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl NshStore for MemoryNshStore {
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
            self.inner
                .latest_bundle(app_id, channel)
                .await
                .map(|opt| opt.map(NshPackageRecord::from))
                .map_err(NshError::from)
        })
    }

    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
        Box::pin(async move {
            self.inner
                .list_bundles(app_id, channel, limit)
                .await
                .map(|rows| rows.into_iter().map(NshPackageRecord::from).collect())
                .map_err(NshError::from)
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
            self.inner
                .latest_runtime_release(app_id, channel)
                .await
                .map(|opt| opt.map(NshAppRelease::from))
                .map_err(NshError::from)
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
            self.inner
                .latest_revocation_list(app_id)
                .await
                .map(|opt| opt.map(NshRevocationList::from))
                .map_err(NshError::from)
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
            self.inner
                .get_asset_blob(app_id, channel, file_name)
                .await
                .map(|opt| opt.map(|b| b.to_vec()))
                .map_err(NshError::from)
        })
    }
}
