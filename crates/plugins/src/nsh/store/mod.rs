mod adapter;
mod memory;
#[cfg(feature = "nsh-sql")]
mod sql;
#[cfg(test)]
mod tests;

pub(crate) use adapter::NshToDeliveryStoreAdapter;
pub(super) use adapter::wrap_delivery_store;
pub use memory::MemoryNshStore;
#[cfg(feature = "nsh-sql")]
pub use sql::{SqlNshStore, nsh_migrations, nsh_migrations_with_tables};

#[cfg(feature = "nsh-sql")]
use crate::delivery::DeliveryTables;
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList, NshTablesError};
#[cfg(feature = "nsh-sql")]
use kxed_core::database::MAX_TABLE_NAME_LEN;
use kxed_core::database::{
    prefixed_table_name, validate_distinct_table_names, validate_table_name, validate_table_prefix,
};
use std::future::Future;
use std::pin::Pin;

pub type NshStoreFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, NshError>> + Send + 'a>>;

/// 默认 `.nshpkg` 包元数据表名。
pub const DEFAULT_NSH_PACKAGES_TABLE: &str = "kxed_nsh_packages";
/// 默认原生 App 版本发布表名。
pub const DEFAULT_NSH_APP_RELEASES_TABLE: &str = "kxed_nsh_app_releases";
/// 默认签名吊销列表表名。
pub const DEFAULT_NSH_REVOCATIONS_TABLE: &str = "kxed_nsh_revocations";
/// 默认二进制资产表名（可选：业务也可将大文件托管到 `ObjectStore`）。
pub const DEFAULT_NSH_BLOBS_TABLE: &str = "kxed_nsh_blobs";

#[cfg_attr(feature = "nsh-sql", doc = "[`SqlNshStore`] 使用的 4 张物理表的表名。")]
#[cfg_attr(
    not(feature = "nsh-sql"),
    doc = "启用 `nsh-sql` 后，`SqlNshStore` 使用这里配置的 4 个表名。"
)]
/// 默认使用 `kxed_nsh_*`，可用 [`Self::with_prefix`] 统一改前缀，也可逐表指定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NshTables {
    pub packages: String,
    pub app_releases: String,
    pub revocations: String,
    pub blobs: String,
}

impl Default for NshTables {
    fn default() -> Self {
        Self {
            packages: DEFAULT_NSH_PACKAGES_TABLE.to_owned(),
            app_releases: DEFAULT_NSH_APP_RELEASES_TABLE.to_owned(),
            revocations: DEFAULT_NSH_REVOCATIONS_TABLE.to_owned(),
            blobs: DEFAULT_NSH_BLOBS_TABLE.to_owned(),
        }
    }
}

impl NshTables {
    /// 按统一前缀生成 4 张表名（如 `"hub"` -> `hub_nsh_packages` 等）。
    pub fn with_prefix(prefix: &str) -> Result<Self, NshTablesError> {
        validate_table_prefix(prefix)?;
        let tables = Self {
            packages: prefixed_table_name(prefix, "nsh_packages")?,
            app_releases: prefixed_table_name(prefix, "nsh_app_releases")?,
            revocations: prefixed_table_name(prefix, "nsh_revocations")?,
            blobs: prefixed_table_name(prefix, "nsh_blobs")?,
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 显式指定全部 4 张表名并校验合法性与互异。
    pub fn new(
        packages: impl Into<String>,
        app_releases: impl Into<String>,
        revocations: impl Into<String>,
        blobs: impl Into<String>,
    ) -> Result<Self, NshTablesError> {
        let tables = Self {
            packages: packages.into(),
            app_releases: app_releases.into(),
            revocations: revocations.into(),
            blobs: blobs.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验全部表名符合 SQL 标识符规范且互不重复。
    pub fn validate(&self) -> Result<(), NshTablesError> {
        for name in [
            &self.packages,
            &self.app_releases,
            &self.revocations,
            &self.blobs,
        ] {
            validate_table_name(name)?;
        }
        validate_distinct_table_names(&[
            self.packages.as_str(),
            self.app_releases.as_str(),
            self.revocations.as_str(),
            self.blobs.as_str(),
        ])
        .map_err(|err| NshTablesError::DuplicateTableName(err.to_string()))?;
        Ok(())
    }

    /// 映射为通用 [`DeliveryTables`]，保留 `kxed_nsh_*` 物理表名兼容性。
    #[cfg(feature = "nsh-sql")]
    pub(crate) fn to_delivery_tables(&self) -> DeliveryTables {
        let packs_candidate = self
            .packages
            .strip_suffix("_packages")
            .map(|prefix| format!("{prefix}_packs"))
            .unwrap_or_else(|| format!("{}_packs", self.packages));
        let packs = if packs_candidate.len() <= MAX_TABLE_NAME_LEN {
            packs_candidate
        } else {
            let max_prefix = MAX_TABLE_NAME_LEN - "_packs".len();
            format!("{}_packs", &self.packages[..max_prefix])
        };
        DeliveryTables {
            bundles: self.packages.clone(),
            runtimes: self.app_releases.clone(),
            packs,
            revocations: self.revocations.clone(),
            blobs: self.blobs.clone(),
        }
    }
}

/// Native Shell 服务端持久化存储契约（Trait 一等公民，宿主可用内存、默认 SQL、业务自有表或对象存储完全替换）。
pub trait NshStore: Send + Sync + 'static {
    /// 是否为进程内存储（例如 [`MemoryNshStore`]）；多进程拓扑下由 `object_store` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 写入一条 `.nshpkg` 发布记录（须保证同 `(app_id, channel)` 下 `build` 严格递增）。
    fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()>;

    /// 读取 `(app_id, channel)` 下最新的 `.nshpkg` 记录（按 `build DESC`）。
    fn latest_package<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshPackageRecord>>;

    /// 列出 `(app_id, channel)` 下按 `build DESC` 排序的 `.nshpkg` 历史（至多 `limit` 条）。
    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>>;

    /// 写入一条原生 App 整包发布记录（须保证同 `(app_id, channel)` 下 `build` 严格递增）。
    fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()>;

    /// 读取 `(app_id, channel)` 下最新的原生 App 发布记录（按 `build DESC`）。
    fn latest_app_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshAppRelease>>;

    /// 写入最新吊销列表（须保证同 `app_id` 下 `sequence` 严格递增，防止旧列表重放）。
    fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()>;

    /// 读取指定 `app_id` 最新的吊销列表。
    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> NshStoreFuture<'a, Option<NshRevocationList>>;

    /// 保存同源分发资产字节（`.nshpkg`、桌面/移动归档或 zstd 差分补丁）。
    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Vec<u8>,
    ) -> NshStoreFuture<'a, ()>;

    /// 读取同源分发资产字节。
    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> NshStoreFuture<'a, Option<Vec<u8>>>;
}
