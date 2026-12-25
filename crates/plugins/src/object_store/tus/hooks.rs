use super::TusError;
use crate::object_store::ObjectPath;
use async_trait::async_trait;
use kxed_core::http::HeaderMap;
use std::collections::BTreeMap;

/// `POST` 创建上传会话时交给 [`TusHooks::authorize_create`] 的上下文数据。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct TusCreateRequest {
    pub upload_id: String,
    pub upload_length: u64,
    pub metadata: BTreeMap<String, String>,
    pub headers: HeaderMap,
}

/// 上传完成后交给 [`TusHooks::on_complete`] 的对象结果。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct TusCompletedUpload {
    pub upload_id: String,
    pub path: ObjectPath,
    pub size: u64,
    pub metadata: BTreeMap<String, String>,
    pub e_tag: Option<String>,
    pub version: Option<String>,
}

/// 业务侧接入 TUS 1.0 的回调钩子：创建阶段鉴权并确定对象键，完成后接收通知。
#[async_trait]
pub trait TusHooks: Send + Sync + 'static {
    /// 校验上传请求并返回最终落盘的对象路径；拒绝时返回 [`TusError::Forbidden`] 或 [`TusError::Rejected`]。
    async fn authorize_create(&self, request: &TusCreateRequest) -> Result<ObjectPath, TusError>;

    /// 所有字节已持久化到最终对象路径后触发；默认空操作。
    async fn on_complete(&self, _completed: &TusCompletedUpload) -> Result<(), TusError> {
        Ok(())
    }
}
