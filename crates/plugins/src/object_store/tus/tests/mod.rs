mod concurrency;
mod local;
mod multipart;
mod protocol;

use super::*;
use crate::cache::{Cache, CachePlugin};
use crate::object_store::{ObjectPath, ObjectStoreClient};
use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, Response, StatusCode};
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessTopology};
use object_store::memory::InMemory;
use object_store::multipart::{MultipartStore, PartId};
use object_store::path::Path;
use object_store::{MultipartId, PutMultipartOptions, PutPayload, PutResult};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

pub(super) async fn memory_cache() -> Cache {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let cache = manager
        .app_state()
        .require::<Cache>()
        .unwrap()
        .as_ref()
        .clone();
    std::mem::forget(manager);
    cache
}

#[derive(Debug, Clone)]
pub(super) struct RecordedPart {
    pub(super) path: String,
    pub(super) multipart_id: String,
    pub(super) part_idx: usize,
    pub(super) len: usize,
}

#[derive(Default)]
pub(super) struct MultipartRecorder {
    pub(super) created: Mutex<Vec<(String, String)>>,
    pub(super) parts: Mutex<Vec<RecordedPart>>,
    pub(super) completed: Mutex<Vec<(String, String, usize)>>,
    pub(super) aborted: Mutex<Vec<(String, String)>>,
    pub(super) part_delay_ms: AtomicU64,
}

pub(super) struct RecordingMultipartStore {
    inner: Arc<InMemory>,
    recorder: Arc<MultipartRecorder>,
}

impl RecordingMultipartStore {
    pub(super) fn client() -> (ObjectStoreClient, Arc<MultipartRecorder>) {
        let inner = Arc::new(InMemory::new());
        let recorder = Arc::new(MultipartRecorder::default());
        let wrapper = Arc::new(Self {
            inner: inner.clone(),
            recorder: recorder.clone(),
        });
        let client = ObjectStoreClient::new(inner).with_multipart_store(wrapper);
        (client, recorder)
    }
}

#[async_trait]
impl MultipartStore for RecordingMultipartStore {
    async fn create_multipart(&self, path: &Path) -> object_store::Result<MultipartId> {
        let id = self.inner.create_multipart(path).await?;
        self.recorder
            .created
            .lock()
            .unwrap()
            .push((path.to_string(), id.clone()));
        Ok(id)
    }

    async fn create_multipart_opts(
        &self,
        path: &Path,
        opts: PutMultipartOptions,
    ) -> object_store::Result<MultipartId> {
        let id = self.inner.create_multipart_opts(path, opts).await?;
        self.recorder
            .created
            .lock()
            .unwrap()
            .push((path.to_string(), id.clone()));
        Ok(id)
    }

    async fn put_part(
        &self,
        path: &Path,
        id: &MultipartId,
        part_idx: usize,
        data: PutPayload,
    ) -> object_store::Result<PartId> {
        let delay = self.recorder.part_delay_ms.load(Ordering::Relaxed);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let len = data.content_length();
        let part_id = self.inner.put_part(path, id, part_idx, data).await?;
        self.recorder.parts.lock().unwrap().push(RecordedPart {
            path: path.to_string(),
            multipart_id: id.clone(),
            part_idx,
            len,
        });
        Ok(part_id)
    }

    async fn complete_multipart(
        &self,
        path: &Path,
        id: &MultipartId,
        parts: Vec<PartId>,
    ) -> object_store::Result<PutResult> {
        let count = parts.len();
        let result = self.inner.complete_multipart(path, id, parts).await?;
        self.recorder
            .completed
            .lock()
            .unwrap()
            .push((path.to_string(), id.clone(), count));
        Ok(result)
    }

    async fn abort_multipart(&self, path: &Path, id: &MultipartId) -> object_store::Result<()> {
        self.inner.abort_multipart(path, id).await?;
        self.recorder
            .aborted
            .lock()
            .unwrap()
            .push((path.to_string(), id.clone()));
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct RecordingHooks {
    pub(super) prefix: String,
    pub(super) deny_create: bool,
    pub(super) completed: Mutex<Vec<TusCompletedUpload>>,
    pub(super) created: Mutex<Vec<TusCreateRequest>>,
}

impl RecordingHooks {
    pub(super) fn with_prefix(prefix: &str) -> Arc<Self> {
        Arc::new(Self {
            prefix: prefix.to_owned(),
            ..Self::default()
        })
    }

    pub(super) fn denying() -> Arc<Self> {
        Arc::new(Self {
            deny_create: true,
            ..Self::default()
        })
    }
}

#[async_trait]
impl TusHooks for RecordingHooks {
    async fn authorize_create(&self, request: &TusCreateRequest) -> Result<ObjectPath, TusError> {
        self.created.lock().unwrap().push(request.clone());
        if self.deny_create {
            return Err(TusError::Forbidden("upload denied by policy".to_owned()));
        }
        let name = request
            .metadata
            .get("filename")
            .cloned()
            .unwrap_or_else(|| format!("{}.bin", request.upload_id));
        let path = if self.prefix.is_empty() {
            name
        } else {
            format!("{}/{name}", self.prefix.trim_matches('/'))
        };
        Ok(ObjectPath::from(path))
    }

    async fn on_complete(&self, completed: &TusCompletedUpload) -> Result<(), TusError> {
        self.completed.lock().unwrap().push(completed.clone());
        Ok(())
    }
}

pub(super) fn mount_router(service: &TusService) -> Router {
    Router::new().nest("/uploads", service.router())
}

pub(super) fn sha256_header(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("sha256 {}", STANDARD.encode(digest))
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(super) fn encode_metadata(entries: &[(&str, &str)]) -> String {
    entries
        .iter()
        .map(|(key, value)| format!("{key} {}", STANDARD.encode(value)))
        .collect::<Vec<_>>()
        .join(",")
}

pub(super) fn deterministic_bytes(len: usize) -> Bytes {
    let mut data = Vec::with_capacity(len);
    let mut state: u64 = 0x517c_c1b7_2722_0a95;
    for _ in 0..len {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        data.push((state >> 32) as u8);
    }
    Bytes::from(data)
}

pub(super) async fn send(router: &Router, request: Request<Body>) -> Response<Body> {
    router.clone().oneshot(request).await.unwrap()
}

pub(super) async fn create_session(
    router: &Router,
    length: u64,
    metadata: Option<&str>,
) -> (StatusCode, Response<Body>) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/uploads")
        .header("Tus-Resumable", TUS_VERSION)
        .header("Upload-Length", length.to_string());
    if let Some(meta) = metadata {
        builder = builder.header("Upload-Metadata", meta);
    }
    let response = send(router, builder.body(Body::empty()).unwrap()).await;
    (response.status(), response)
}

pub(super) async fn patch_chunk(
    router: &Router,
    location: &str,
    offset: u64,
    chunk: Bytes,
    checksum: Option<String>,
) -> Response<Body> {
    let mut builder = Request::builder()
        .method(Method::PATCH)
        .uri(location)
        .header("Tus-Resumable", TUS_VERSION)
        .header(header::CONTENT_TYPE, "application/offset+octet-stream")
        .header("Upload-Offset", offset.to_string());
    if let Some(value) = checksum {
        builder = builder.header("Upload-Checksum", value);
    }
    send(router, builder.body(Body::from(chunk)).unwrap()).await
}

pub(super) async fn head_session(router: &Router, location: &str) -> Response<Body> {
    let request = Request::builder()
        .method(Method::HEAD)
        .uri(location)
        .header("Tus-Resumable", TUS_VERSION)
        .body(Body::empty())
        .unwrap();
    send(router, request).await
}

pub(super) async fn delete_session(router: &Router, location: &str) -> Response<Body> {
    let request = Request::builder()
        .method(Method::DELETE)
        .uri(location)
        .header("Tus-Resumable", TUS_VERSION)
        .body(Body::empty())
        .unwrap();
    send(router, request).await
}

pub(super) fn header_str<'a>(response: &'a Response<Body>, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}
