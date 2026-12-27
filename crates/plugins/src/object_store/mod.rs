//! 为 kxed 提供对象存储：`object_store.s3.*` 连接 S3 兼容存储，`object_store.local.root` 改用本机目录，`object_store.disks.<name>.*` 另配具名存储；start 时把 [`ObjectStoreClient`] 放进 AppState，每个请求都有超时上限。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};
//!
//! async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
//!     let bytes = ctx.object_store()?.get(&ObjectPath::from("avatars/ada.png")).await?;
//!     Ok(bytes.to_vec())
//! }
//! ```

mod config;
mod ctx;
mod disks;
mod events;
mod local;
mod plugin;
mod settings;
mod store;
mod trace;
#[cfg(feature = "object-store-tus")]
mod tus;
#[cfg(feature = "object-store-multipart")]
mod upload;

pub use config::S3Config;
pub use ctx::AppCtxObjectStore;
pub use events::{
    DEFAULT_EVENT_CHANNEL_CAPACITY, ObjectStoreEvent, ObjectStoreEventBus, ObjectStoreOperation,
    redact_path_summary,
};
pub use local::LocalStoreConfig;
pub use object_store;
/// 对象 key：`ObjectPath::from("avatars/42")` 按 `/` 分段，`.` 与 `..` 段被编码成普通名字。
pub use object_store::path::Path as ObjectPath;
pub use object_store::signer::SignedUrlOptions;
pub use plugin::{ObjectStoreCapability, ObjectStorePlugin};
pub use settings::ObjectStoreConfig;
#[cfg(feature = "object-store-s3")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store-s3")))]
pub use store::S3ClientPool;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use store::fuzz_entry;
pub use store::{
    MAX_LIST_PAGE, MediaKind, MediaProbe, ObjectPage, ObjectReader, ObjectStoreClient,
    ObjectStoreError, ObjectStoreMirrorPolicy, ObjectWriter, VariantFit, VariantSpec,
    VersionedDeleter, classify_media_kind, probe_image_dimensions, sniff_media,
};
#[cfg(feature = "object-store-tus")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store-tus")))]
pub use tus::{
    CacheTusSessionStore, DEFAULT_LOCK_LEASE, DEFAULT_LOCK_WAIT, DEFAULT_MAX_PATCH_BYTES,
    DEFAULT_MAX_SIZE_BYTES, DEFAULT_PART_SIZE_BYTES, DEFAULT_SESSION_LIFETIME,
    DEFAULT_STAGING_PREFIX, MIN_PART_SIZE_BYTES, TUS_VERSION, TusCompletedUpload, TusConfig,
    TusCreateRequest, TusError, TusHooks, TusService, TusSession, TusSessionLock, TusSessionStore,
    TusSweepReport,
};
#[cfg(feature = "object-store-multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store-multipart")))]
pub use upload::{FilePartStore, StoredFile};

#[cfg(doctest)]
mod readme_examples {}
