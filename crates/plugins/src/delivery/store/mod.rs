mod memory;
#[cfg(feature = "delivery-sql")]
mod sql;

pub use memory::MemoryDeliveryStore;
#[cfg(feature = "delivery-sql")]
pub use sql::{SqlDeliveryStore, delivery_migrations, delivery_migrations_with_tables};

use crate::delivery::crypto::sha256_hex;
use crate::delivery::{
    BundleRelease, DeliveryError, DeliveryTablesError, PackRelease, RevocationList, RuntimeRelease,
};
use bytes::Bytes;
use kxed_core::database::{
    prefixed_table_name, validate_distinct_table_names, validate_table_name, validate_table_prefix,
};
use std::future::Future;
use std::pin::Pin;

pub type DeliveryStoreFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DeliveryError>> + Send + 'a>>;

/// 默认热更新包元数据表名。
pub const DEFAULT_DELIVERY_BUNDLES_TABLE: &str = "kxed_delivery_bundles";
/// 默认原生底座版本发布表名。
pub const DEFAULT_DELIVERY_RUNTIMES_TABLE: &str = "kxed_delivery_runtimes";
/// 默认按需资源分包与子应用包元数据表名。
pub const DEFAULT_DELIVERY_PACKS_TABLE: &str = "kxed_delivery_packs";
/// 默认签名吊销列表表名。
pub const DEFAULT_DELIVERY_REVOCATIONS_TABLE: &str = "kxed_delivery_revocations";
/// 默认二进制资产表名。
pub const DEFAULT_DELIVERY_BLOBS_TABLE: &str = "kxed_delivery_blobs";

#[cfg_attr(
    feature = "delivery-sql",
    doc = "[`SqlDeliveryStore`] 使用的 5 张物理表的表名。"
)]
#[cfg_attr(
    not(feature = "delivery-sql"),
    doc = "启用 `delivery-sql` 后，`SqlDeliveryStore` 使用这里配置的 5 个表名。"
)]
/// 默认使用 `kxed_delivery_*`，可用 [`Self::with_prefix`] 统一改前缀，也可逐表指定，支持映射到 `kxed_nsh_*`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryTables {
    pub bundles: String,
    pub runtimes: String,
    pub packs: String,
    pub revocations: String,
    pub blobs: String,
}

impl Default for DeliveryTables {
    fn default() -> Self {
        Self {
            bundles: DEFAULT_DELIVERY_BUNDLES_TABLE.to_owned(),
            runtimes: DEFAULT_DELIVERY_RUNTIMES_TABLE.to_owned(),
            packs: DEFAULT_DELIVERY_PACKS_TABLE.to_owned(),
            revocations: DEFAULT_DELIVERY_REVOCATIONS_TABLE.to_owned(),
            blobs: DEFAULT_DELIVERY_BLOBS_TABLE.to_owned(),
        }
    }
}

impl DeliveryTables {
    /// 按统一前缀生成 5 张表名（如 `"hub"` -> `hub_delivery_bundles` 等）。
    pub fn with_prefix(prefix: &str) -> Result<Self, DeliveryTablesError> {
        validate_table_prefix(prefix)?;
        let tables = Self {
            bundles: prefixed_table_name(prefix, "delivery_bundles")?,
            runtimes: prefixed_table_name(prefix, "delivery_runtimes")?,
            packs: prefixed_table_name(prefix, "delivery_packs")?,
            revocations: prefixed_table_name(prefix, "delivery_revocations")?,
            blobs: prefixed_table_name(prefix, "delivery_blobs")?,
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 兼容现有 NSH 默认物理表名（`kxed_nsh_packages`、`kxed_nsh_app_releases`、`kxed_nsh_packs`、`kxed_nsh_revocations`、`kxed_nsh_blobs`）。
    pub fn nsh_compat() -> Self {
        Self {
            bundles: "kxed_nsh_packages".to_owned(),
            runtimes: "kxed_nsh_app_releases".to_owned(),
            packs: "kxed_nsh_packs".to_owned(),
            revocations: "kxed_nsh_revocations".to_owned(),
            blobs: "kxed_nsh_blobs".to_owned(),
        }
    }

    /// 按统一前缀生成兼容 NSH 命名约定的 5 张表名（如 `"hub"` -> `hub_nsh_packages` 等）。
    pub fn nsh_with_prefix(prefix: &str) -> Result<Self, DeliveryTablesError> {
        validate_table_prefix(prefix)?;
        let tables = Self {
            bundles: prefixed_table_name(prefix, "nsh_packages")?,
            runtimes: prefixed_table_name(prefix, "nsh_app_releases")?,
            packs: prefixed_table_name(prefix, "nsh_packs")?,
            revocations: prefixed_table_name(prefix, "nsh_revocations")?,
            blobs: prefixed_table_name(prefix, "nsh_blobs")?,
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 显式指定全部 5 张表名并校验合法性与互异。
    pub fn new(
        bundles: impl Into<String>,
        runtimes: impl Into<String>,
        packs: impl Into<String>,
        revocations: impl Into<String>,
        blobs: impl Into<String>,
    ) -> Result<Self, DeliveryTablesError> {
        let tables = Self {
            bundles: bundles.into(),
            runtimes: runtimes.into(),
            packs: packs.into(),
            revocations: revocations.into(),
            blobs: blobs.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验全部表名符合 SQL 标识符规范且互不重复。
    pub fn validate(&self) -> Result<(), DeliveryTablesError> {
        for name in [
            &self.bundles,
            &self.runtimes,
            &self.packs,
            &self.revocations,
            &self.blobs,
        ] {
            validate_table_name(name)?;
        }
        validate_distinct_table_names(&[
            self.bundles.as_str(),
            self.runtimes.as_str(),
            self.packs.as_str(),
            self.revocations.as_str(),
            self.blobs.as_str(),
        ])
        .map_err(|err| DeliveryTablesError::DuplicateTableName(err.to_string()))?;
        Ok(())
    }
}

/// 生成分包资产在共享 `blobs` 表中的隔离键，避免与主包文件名冲突或超过 191 字节上限。
#[cfg(feature = "delivery-sql")]
pub(crate) fn pack_blob_key(pack_id: &str, file_name: &str) -> String {
    let mut raw = Vec::with_capacity(pack_id.len() + 1 + file_name.len());
    raw.extend_from_slice(pack_id.as_bytes());
    raw.push(0);
    raw.extend_from_slice(file_name.as_bytes());
    format!("pack:{}", sha256_hex(&raw))
}

/// 通用交付与吊销控制面持久化存储契约（Trait 一等公民，宿主可用内存、默认 SQL、业务自有表或对象存储替换）。
pub trait DeliveryStore: Send + Sync + 'static {
    /// 是否为进程内存储（例如 [`MemoryDeliveryStore`]）；多进程拓扑下由 `object_store` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 写入一条热更新包发布记录（须保证同 `(app_id, channel)` 下 `build` 严格递增）。
    fn put_bundle(&self, record: BundleRelease) -> DeliveryStoreFuture<'_, ()>;

    /// 读取 `(app_id, channel)` 下最新的热更新包记录（按 `build DESC`）。
    fn latest_bundle<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<BundleRelease>>;

    /// 列出 `(app_id, channel)` 下按 `build DESC` 排序的热更新包历史（至多 `limit` 条）。
    fn list_bundles<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<BundleRelease>>;

    /// 写入一条原生底座整包发布记录（须保证同 `(app_id, channel)` 下 `build` 严格递增）。
    fn put_runtime_release(&self, release: RuntimeRelease) -> DeliveryStoreFuture<'_, ()>;

    /// 读取 `(app_id, channel)` 下最新的原生底座发布记录（按 `build DESC`）。
    fn latest_runtime_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RuntimeRelease>>;

    /// 写入一条按需分包或子应用包发布记录（须保证同 `(app_id, channel, pack_id)` 下 `build` 严格递增）。
    fn put_pack(&self, pack: PackRelease) -> DeliveryStoreFuture<'_, ()>;

    /// 读取 `(app_id, channel, pack_id)` 下最新的分包记录（按 `build DESC`）。
    fn latest_pack<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<PackRelease>>;

    /// 列出 `(app_id, channel, pack_id)` 下按 `build DESC` 排序的分包历史（至多 `limit` 条）。
    fn list_packs<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        limit: usize,
    ) -> DeliveryStoreFuture<'a, Vec<PackRelease>>;

    /// 列出 `(app_id, channel)` 下已发布的所有不同 `pack_id`。
    fn list_pack_ids<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> DeliveryStoreFuture<'a, Vec<String>>;

    /// 写入最新吊销列表（须保证同 `app_id` 下 `sequence` 严格递增，防止旧列表重放）。
    fn put_revocation_list(&self, list: RevocationList) -> DeliveryStoreFuture<'_, ()>;

    /// 读取指定 `app_id` 最新的吊销列表。
    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<RevocationList>>;

    /// 保存同源分发资产字节（`WebBundle`、`.nshpkg`、桌面/移动归档或 zstd 差分补丁）。
    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()>;

    /// 读取同源分发资产字节。
    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<Bytes>>;

    /// 读取同源分发资产字节及其 SHA-256 摘要（默认实现按需计算，内存后端可直接返回预计算值避免热路径重复哈希）。
    fn get_asset_blob_with_sha256<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>> {
        Box::pin(async move {
            let Some(bytes) = self.get_asset_blob(app_id, channel, file_name).await? else {
                return Ok(None);
            };
            let digest = sha256_hex(&bytes);
            Ok(Some((bytes, digest)))
        })
    }

    /// 保存分包资产字节。
    fn put_pack_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
        bytes: Bytes,
    ) -> DeliveryStoreFuture<'a, ()>;

    /// 读取分包资产字节及 SHA-256 摘要。
    fn get_pack_blob_with_sha256<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        pack_id: &'a str,
        file_name: &'a str,
    ) -> DeliveryStoreFuture<'a, Option<(Bytes, String)>>;
}
