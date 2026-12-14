use super::{NshStore, NshStoreFuture, NshTables};
#[cfg(feature = "seaorm-migration")]
use crate::delivery::delivery_migrations_with_tables;
use crate::delivery::{DeliveryStore, SqlDeliveryStore};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use crate::seaorm::sea_orm::DatabaseConnection;
use bytes::Bytes;

/// 可选默认 SQL [`NshStore`] 实现（委托 [`SqlDeliveryStore`]，保留 `kxed_nsh_*` 默认表名与 [`NshTables`] 配置）。
#[derive(Clone)]
pub struct SqlNshStore {
    inner: SqlDeliveryStore,
    tables: NshTables,
}

impl SqlNshStore {
    /// 使用默认 `kxed_nsh_*` 表名构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, NshTables::default())
    }

    /// 使用自定义 [`NshTables`] 表名构造。
    pub fn with_tables(db: DatabaseConnection, tables: NshTables) -> Self {
        let inner = SqlDeliveryStore::with_tables(db, tables.to_delivery_tables());
        Self { inner, tables }
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &NshTables {
        &self.tables
    }

    /// 幂等建表并在存量 `kxed_nsh_*` 表上按需补齐新列。
    pub async fn ensure_schema(&self) -> Result<(), NshError> {
        self.inner.ensure_schema().await.map_err(NshError::from)
    }
}

/// 返回使用默认 `kxed_nsh_*` 表名的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    nsh_migrations_with_tables(NshTables::default())
}

/// 返回使用自定义 [`NshTables`] 的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations_with_tables(
    tables: NshTables,
) -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    delivery_migrations_with_tables(tables.to_delivery_tables())
}

impl NshStore for SqlNshStore {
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
