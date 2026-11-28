pub use kxed_plugins::object_store::{
    object_store, AppCtxObjectStore, LocalStoreConfig, ObjectPage, ObjectPath, ObjectReader,
    ObjectStoreCapability, ObjectStoreClient, ObjectStoreConfig, ObjectStoreError,
    ObjectStoreMirrorPolicy, ObjectStorePlugin, ObjectWriter, S3Config, VariantSpec, MAX_LIST_PAGE,
};
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use kxed_plugins::object_store::{FilePartStore, StoredFile};
