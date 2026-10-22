//! 为 kxed 提供对象存储：`object_store.s3.*` 连接 S3 兼容存储，`object_store.local.root` 改用本机目录，
//! `object_store.disks.<name>.*` 另配具名存储；start 时把 [`ObjectStoreClient`] 放进 AppState，每个请求都有超时上限。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};
//!
//! async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
//!     let bytes = ctx.object_store()?.get(&ObjectPath::from("avatars/ada.png")).await?;
//!     Ok(bytes.to_vec())
//! }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod disks;
mod local;
mod plugin;
mod settings;
mod store;
#[cfg(feature = "multipart")]
mod upload;

pub use config::S3Config;
pub use ctx::AppCtxObjectStore;
pub use local::LocalStoreConfig;
pub use object_store;
/// 对象 key：`ObjectPath::from("avatars/42")` 按 `/` 分段，`.` 与 `..` 段被编码成普通名字。
pub use object_store::path::Path as ObjectPath;
pub use plugin::{ObjectStoreCapability, ObjectStorePlugin};
pub use settings::ObjectStoreConfig;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use store::fuzz_entry;
pub use store::{
    ObjectPage, ObjectReader, ObjectStoreClient, ObjectStoreError, ObjectStoreMirrorPolicy,
    ObjectWriter, VariantSpec, MAX_LIST_PAGE,
};
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use upload::{FilePartStore, StoredFile};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
