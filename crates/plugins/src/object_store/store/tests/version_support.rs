use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use object_store::path::Path;
use object_store::{
    Attributes, CopyOptions, GetOptions, GetResult, GetResultPayload, ListResult, MultipartUpload,
    ObjectMeta, ObjectStore, PutMultipartOptions, PutOptions, PutPayload, PutResult, RenameOptions,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

use super::super::VersionedDeleter;

fn not_impl(op: &'static str) -> object_store::Error {
    object_store::Error::NotImplemented {
        operation: op.into(),
        implementer: "VersionedMemoryStore".into(),
    }
}

#[derive(Debug, Clone)]
struct VersionEntry {
    version: String,
    data: Bytes,
}

#[derive(Debug, Default)]
pub(super) struct VersionedMemoryStore {
    next_seq: AtomicUsize,
    pub(super) head_calls: AtomicUsize,
    pub(super) plain_delete_calls: AtomicUsize,
    pub(super) version_delete_calls: AtomicUsize,
    objects: Mutex<HashMap<Path, Vec<VersionEntry>>>,
    delete_gate: Mutex<Option<Arc<Barrier>>>,
}

impl std::fmt::Display for VersionedMemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VersionedMemoryStore")
    }
}

impl VersionedMemoryStore {
    pub(super) fn set_delete_gate(&self, barrier: Option<Arc<Barrier>>) {
        *self.delete_gate.lock().unwrap() = barrier;
    }

    fn meta_for(location: &Path, entry: &VersionEntry) -> ObjectMeta {
        ObjectMeta {
            location: location.clone(),
            last_modified: std::time::SystemTime::now().into(),
            size: entry.data.len() as u64,
            e_tag: Some(format!("\"{}\"", entry.version)),
            version: Some(entry.version.clone()),
        }
    }
}

#[async_trait]
impl ObjectStore for VersionedMemoryStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        _: PutOptions,
    ) -> object_store::Result<PutResult> {
        let seq = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let version = format!("v{seq}");
        let data: Bytes = payload.into();
        self.objects
            .lock()
            .unwrap()
            .entry(location.clone())
            .or_default()
            .push(VersionEntry {
                version: version.clone(),
                data,
            });
        Ok(PutResult {
            e_tag: Some(format!("\"{version}\"")),
            version: Some(version),
            extensions: Default::default(),
        })
    }

    async fn put_multipart_opts(
        &self,
        _: &Path,
        _: PutMultipartOptions,
    ) -> object_store::Result<Box<dyn MultipartUpload>> {
        Err(not_impl("put_multipart_opts"))
    }

    async fn get_opts(
        &self,
        location: &Path,
        options: GetOptions,
    ) -> object_store::Result<GetResult> {
        if options.head && options.version.is_none() {
            self.head_calls.fetch_add(1, Ordering::SeqCst);
        }
        let objects = self.objects.lock().unwrap();
        let versions = objects
            .get(location)
            .ok_or_else(|| object_store::Error::NotFound {
                path: location.to_string(),
                source: "object missing".into(),
            })?;
        let entry = match options.version.as_deref() {
            Some(wanted) => versions
                .iter()
                .find(|entry| entry.version == wanted)
                .cloned()
                .ok_or_else(|| object_store::Error::NotFound {
                    path: location.to_string(),
                    source: format!("version {wanted} missing").into(),
                })?,
            None => versions
                .last()
                .cloned()
                .ok_or_else(|| object_store::Error::NotFound {
                    path: location.to_string(),
                    source: "object missing".into(),
                })?,
        };
        let meta = Self::meta_for(location, &entry);
        let len = entry.data.len() as u64;
        let payload = if options.head {
            GetResultPayload::Stream(futures_util::stream::empty().boxed())
        } else {
            GetResultPayload::Stream(
                futures_util::stream::once(futures_util::future::ready(Ok(entry.data))).boxed(),
            )
        };
        Ok(GetResult {
            payload,
            meta,
            range: 0..len,
            attributes: Attributes::default(),
            extensions: Default::default(),
        })
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, object_store::Result<Path>>,
    ) -> BoxStream<'static, object_store::Result<Path>> {
        self.plain_delete_calls.fetch_add(1, Ordering::SeqCst);
        locations
            .map(|res| {
                res.and_then(|path| {
                    Err(object_store::Error::NotSupported {
                        source: format!("unexpected plain delete for {path}").into(),
                    })
                })
            })
            .boxed()
    }

    fn list(&self, _: Option<&Path>) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
        futures_util::stream::empty().boxed()
    }

    async fn list_with_delimiter(&self, _: Option<&Path>) -> object_store::Result<ListResult> {
        Ok(ListResult {
            common_prefixes: Vec::new(),
            objects: Vec::new(),
            extensions: Default::default(),
        })
    }

    async fn copy_opts(&self, _: &Path, _: &Path, _: CopyOptions) -> object_store::Result<()> {
        Err(not_impl("copy_opts"))
    }

    async fn rename_opts(&self, _: &Path, _: &Path, _: RenameOptions) -> object_store::Result<()> {
        Err(not_impl("rename_opts"))
    }
}

#[async_trait]
impl VersionedDeleter for VersionedMemoryStore {
    async fn delete_version(&self, location: &Path, version_id: &str) -> object_store::Result<()> {
        self.version_delete_calls.fetch_add(1, Ordering::SeqCst);
        let gate = self.delete_gate.lock().unwrap().clone();
        if let Some(barrier) = gate {
            barrier.wait().await;
            barrier.wait().await;
        }
        let mut objects = self.objects.lock().unwrap();
        let Some(versions) = objects.get_mut(location) else {
            return Err(object_store::Error::NotFound {
                path: location.to_string(),
                source: "object missing".into(),
            });
        };
        let Some(index) = versions
            .iter()
            .position(|entry| entry.version == version_id)
        else {
            return Err(object_store::Error::NotFound {
                path: location.to_string(),
                source: format!("version {version_id} missing").into(),
            });
        };
        versions.remove(index);
        if versions.is_empty() {
            objects.remove(location);
        }
        Ok(())
    }
}

/// 忽略 `options.version` 并始终返回固定版本标签（或 `None`）的替身，验证客户端不会误采信当前对象。
#[derive(Debug)]
pub(super) struct IgnoringVersionStore {
    pub(super) inner: object_store::memory::InMemory,
    pub(super) returned_version: Option<String>,
}

impl std::fmt::Display for IgnoringVersionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IgnoringVersionStore")
    }
}

#[async_trait]
impl ObjectStore for IgnoringVersionStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> object_store::Result<PutResult> {
        self.inner.put_opts(location, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: PutMultipartOptions,
    ) -> object_store::Result<Box<dyn MultipartUpload>> {
        self.inner.put_multipart_opts(location, opts).await
    }

    async fn get_opts(
        &self,
        location: &Path,
        options: GetOptions,
    ) -> object_store::Result<GetResult> {
        let mut result = self.inner.get_opts(location, options).await?;
        result.meta.version = self.returned_version.clone();
        Ok(result)
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, object_store::Result<Path>>,
    ) -> BoxStream<'static, object_store::Result<Path>> {
        self.inner.delete_stream(locations)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
        self.inner.list(prefix)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> object_store::Result<ListResult> {
        self.inner.list_with_delimiter(prefix).await
    }

    async fn copy_opts(
        &self,
        from: &Path,
        to: &Path,
        opts: CopyOptions,
    ) -> object_store::Result<()> {
        self.inner.copy_opts(from, to, opts).await
    }

    async fn rename_opts(
        &self,
        from: &Path,
        to: &Path,
        opts: RenameOptions,
    ) -> object_store::Result<()> {
        self.inner.rename_opts(from, to, opts).await
    }
}
