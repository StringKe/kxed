//! 通用客户端交付、OTA 热更新、原生底座升级、按需分包与吊销控制面。
//! 统一服务 Tauri、CapacitorJS、自研跨平台 WebView 与 Native Shell。

mod config;
mod crypto;
mod error;
mod events;
mod handle;
mod http;
mod model;
mod plugin;
mod rollout;
mod store;
#[cfg(test)]
mod tests;
mod trace;

pub use config::{DeliveryConfig, DEFAULT_DELIVERY_CHANNEL, DEFAULT_DELIVERY_PREFIX};
pub use crypto::{
    sha256_hex, validate_app_id, validate_asset_file_name, validate_channel, validate_entry_path,
    validate_pack_id, validate_permission, validate_platform_target, verify_ed25519_signature,
    DeliverySigningKey,
};
pub use error::{DeliveryError, DeliveryTablesError};
pub use events::{DeliveryEvent, DeliveryEventEmitter, DeliveryEventKind, DeliveryEventListener};
pub use handle::{AppCtxDelivery, DeliveryHandle};
#[cfg(feature = "nsh")]
pub(crate) use http::router_with_prefix;
pub use model::{
    BundleFormat, BundleRelease, DeliveryManifest, DeliveryManifestBundle,
    DeliveryManifestNotesEntry, DeliveryManifestPack, NewBundleRelease, NewPackRelease,
    NewRuntimeRelease, PackManifest, PackRelease, RevocationList, RuntimePatchAsset,
    RuntimePlatformAsset, RuntimeRelease, SignedDeliveryManifest, SignedPackManifest,
    SparkleAppcastOptions, TauriUpdaterManifest, TauriUpdaterPlatform,
};
pub use plugin::{DeliveryCapability, DeliveryPlugin};
pub use rollout::{rollout_bucket, DeliveryRollout};
#[cfg(feature = "delivery-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "delivery-sql")))]
pub use store::{delivery_migrations, delivery_migrations_with_tables, SqlDeliveryStore};
pub use store::{
    DeliveryStore, DeliveryStoreFuture, DeliveryTables, MemoryDeliveryStore,
    DEFAULT_DELIVERY_BLOBS_TABLE, DEFAULT_DELIVERY_BUNDLES_TABLE, DEFAULT_DELIVERY_PACKS_TABLE,
    DEFAULT_DELIVERY_REVOCATIONS_TABLE, DEFAULT_DELIVERY_RUNTIMES_TABLE,
};
