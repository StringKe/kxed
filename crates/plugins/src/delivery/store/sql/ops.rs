use super::SqlDeliveryStore;
use crate::delivery::store::{DeliveryStore, DeliveryStoreFuture};
use crate::delivery::{BundleRelease, PackRelease, RevocationList, RuntimeRelease};
use bytes::Bytes;

impl DeliveryStore for SqlDeliveryStore {
    fn is_process_local(&self) -> bool {
        crate::seaorm::is_connection_process_local(&self.db)
    }

    fn check_process_local(&self) -> Result<bool, String> {
        crate::seaorm::check_connection_process_local(&self.db)
    }

    fn put_bundle(&self, record: BundleRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(self.insert_bundle(record))
    }

    fn latest_bundle<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<BundleRelease>> {
        Box::pin(async move {
            let mut rows = self.list_bundles(app_id, channel, 1).await?;
            Ok(rows.pop())
        })
    }

    fn list_bundles<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<BundleRelease>> {
        Box::pin(self.query_bundles(app_id, channel, limit))
    }

    fn put_runtime_release(&self, release: RuntimeRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(self.insert_runtime_release(release))
    }

    fn latest_runtime_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RuntimeRelease>> {
        Box::pin(self.query_latest_runtime_release(app_id, channel))
    }

    fn put_pack(&self, pack: PackRelease) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(self.insert_pack(pack))
    }

    fn latest_pack<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<PackRelease>> {
        Box::pin(async move {
            let mut rows = self.list_packs(app_id, channel, pack_id, 1).await?;
            Ok(rows.pop())
        })
    }

    fn list_packs<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<PackRelease>> {
        Box::pin(self.query_packs(app_id, channel, pack_id, limit))
    }

    fn list_pack_ids<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Vec<String>> {
        Box::pin(self.query_pack_ids(app_id, channel))
    }

    fn put_revocation_list(&self, list: RevocationList) -> DeliveryStoreFuture<'_, ()> {
        Box::pin(self.upsert_revocation_list(list))
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RevocationList>> {
        Box::pin(self.query_latest_revocation_list(app_id))
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()> {
        Box::pin(self.upsert_blob(app_id, channel, file_name, bytes))
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<Bytes>> {
        Box::pin(self.query_blob(app_id, channel, file_name))
    }

    fn put_pack_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()> {
        Box::pin(self.upsert_pack_blob(app_id, channel, pack_id, file_name, bytes))
    }

    fn get_pack_blob_with_sha256<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>> {
        Box::pin(self.query_pack_blob_with_sha256(app_id, channel, pack_id, file_name))
    }
}
