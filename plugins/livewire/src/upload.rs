use crate::Viewer;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type UploadFuture = Pin<Box<dyn Future<Output = Result<UploadedFile, String>> + Send>>;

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

#[derive(Clone)]
pub struct UploadHandler(Arc<dyn Fn(UploadRequest) -> UploadFuture + Send + Sync>);

impl UploadHandler {
    pub fn new<F, Fut>(handler: F) -> Self
    where
        F: Fn(UploadRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<UploadedFile, String>> + Send + 'static,
    {
        Self(Arc::new(move |request| Box::pin(handler(request))))
    }

    pub(crate) async fn upload(&self, request: UploadRequest) -> Result<UploadedFile, String> {
        (self.0)(request).await
    }
}
