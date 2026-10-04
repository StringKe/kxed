use crate::{LiveResult, Viewer};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// handler 返回 `LiveError::unavailable` 表示存储暂时不可用：浏览器得到带 `Retry-After` 的 503，
/// 不计入 handler 失败；其余类别是对这次上传的终局结论，按 kind 映射状态码。
pub type UploadFuture = Pin<Box<dyn Future<Output = LiveResult<UploadedFile>> + Send>>;
pub type UploadDiscardFuture = Pin<Box<dyn Future<Output = LiveResult> + Send>>;

#[derive(Clone, Debug)]
pub struct UploadRequest {
    pub page: String,
    pub field: String,
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub viewer: Viewer,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct UploadedFile {
    pub token: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

type DiscardFn = Arc<dyn Fn(UploadedFile, Viewer) -> UploadDiscardFuture + Send + Sync>;

/// handler 写入的存储对集群中其他进程是否可读。多进程部署里上传与后续读取可能落在
/// 不同进程，宿主据此在集群中拒绝 `ProcessLocal`、对 `Unspecified` 告警。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadLocality {
    #[default]
    Unspecified,
    ProcessLocal,
    Shared,
}

#[derive(Clone)]
pub struct UploadHandler {
    upload: Arc<dyn Fn(UploadRequest) -> UploadFuture + Send + Sync>,
    discard: Option<DiscardFn>,
    locality: UploadLocality,
}

impl UploadHandler {
    pub fn new<F, Fut>(handler: F) -> Self
    where
        F: Fn(UploadRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult<UploadedFile>> + Send + 'static,
    {
        Self {
            upload: Arc::new(move |request| Box::pin(handler(request))),
            discard: None,
            locality: UploadLocality::Unspecified,
        }
    }

    pub fn locality(mut self, locality: UploadLocality) -> Self {
        self.locality = locality;
        self
    }

    pub fn declared_locality(&self) -> UploadLocality {
        self.locality
    }

    /// 字节写完之后、浏览器拿到 200 之前的任一失败都让这份文件失去唯一引用方，
    /// runtime 据此回调删除；不注册时孤儿文件由应用自己的存储回收策略兜底。
    pub fn on_discard<F, Fut>(mut self, discard: F) -> Self
    where
        F: Fn(UploadedFile, Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult> + Send + 'static,
    {
        self.discard = Some(Arc::new(move |file, viewer| {
            Box::pin(discard(file, viewer))
        }));
        self
    }

    pub(crate) async fn upload(&self, request: UploadRequest) -> LiveResult<UploadedFile> {
        (self.upload)(request).await
    }

    pub(crate) async fn discard(&self, file: UploadedFile, viewer: Viewer) -> LiveResult {
        match &self.discard {
            Some(discard) => discard(file, viewer).await,
            None => Ok(()),
        }
    }
}
