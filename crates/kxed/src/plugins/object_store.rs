pub use kxed_plugin_object_store::{
    object_store, AppCtxObjectStore, LocalStoreConfig, ObjectPage, ObjectPath, ObjectReader,
    ObjectStoreCapability, ObjectStoreClient, ObjectStoreConfig, ObjectStoreError,
    ObjectStorePlugin, ObjectWriter, S3Config, MAX_LIST_PAGE,
};
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use kxed_plugin_object_store::{FilePartStore, StoredFile};
