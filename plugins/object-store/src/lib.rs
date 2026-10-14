//! 为 kxed 提供对象存储：`object_store.s3.*` 连接 S3 兼容存储，`object_store.local.root` 改用本机目录，
//! start 时把 [`ObjectStores`] 放进 AppState，每个请求都有超时上限。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugin_object_store::object_store::path::Path;
//! use kxed_plugin_object_store::AppCtxObjectStore;
//!
//! async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
//!     let bytes = ctx.object_stores()?.get(&Path::from("avatars/ada.png")).await?;
//!     Ok(bytes.to_vec())
//! }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod local;
mod plugin;
mod store;
#[cfg(feature = "multipart")]
mod upload;

pub use config::S3Settings;
pub use ctx::AppCtxObjectStore;
pub use local::LocalSettings;
pub use object_store;
pub use plugin::{ObjectStoreCapability, ObjectStorePlugin};
pub use store::{ObjectReader, ObjectStoreError, ObjectStores, ObjectWriter};
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use upload::{FilePartStore, StoredFile};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
