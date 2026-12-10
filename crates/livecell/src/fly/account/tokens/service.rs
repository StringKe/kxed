use super::{
    ApiTokenError, ApiTokenSummary, IssueApiTokenRequest, IssuedApiToken, MAX_API_TOKEN_DAYS,
};
use crate::sdui::{ComponentFuture, Viewer};
use std::future::Future;
use std::sync::Arc;

/// 个人 API Token 后端服务契约：每个方法收可信 `Viewer`，实现必须按登录用户隔离读写、拒绝跨用户越权吊销，并在模拟登录状态下禁止签发。
pub trait ApiTokenService: Send + Sync + 'static {
    /// 列出当前登录用户的活跃个人 API Token 摘要（仅元数据，不含任何明文或哈希）。
    fn list(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<ApiTokenSummary>, ApiTokenError>> + Send;

    /// 为当前登录用户签发个人 API Token，仅本次返回一次性明文。
    fn issue(
        &self,
        viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> impl Future<Output = Result<IssuedApiToken, ApiTokenError>> + Send;

    /// 吊销归属当前登录用户的指定令牌；目标不存在或不属于该用户时返回 `ApiTokenError::NotFound`。
    fn revoke(
        &self,
        viewer: &Viewer,
        token_id: &str,
    ) -> impl Future<Output = Result<(), ApiTokenError>> + Send;

    /// 本服务允许签发的最长有效期天数，缺省为 [`MAX_API_TOKEN_DAYS`]。
    fn max_expiry_days(&self) -> u32 {
        MAX_API_TOKEN_DAYS
    }

    /// 若服务端开启了「暂停签发」模式则返回暂停原因；空串亦表示已暂停（展示层回退默认说明）。
    fn token_issuance_paused_reason(&self) -> Option<&str> {
        None
    }
}

impl<S: ApiTokenService> ApiTokenService for Arc<S> {
    fn list(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<ApiTokenSummary>, ApiTokenError>> + Send {
        S::list(self, viewer)
    }

    fn issue(
        &self,
        viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> impl Future<Output = Result<IssuedApiToken, ApiTokenError>> + Send {
        S::issue(self, viewer, request)
    }

    fn revoke(
        &self,
        viewer: &Viewer,
        token_id: &str,
    ) -> impl Future<Output = Result<(), ApiTokenError>> + Send {
        S::revoke(self, viewer, token_id)
    }

    fn max_expiry_days(&self) -> u32 {
        S::max_expiry_days(self)
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        S::token_issuance_paused_reason(self)
    }
}

trait ErasedApiTokenService: Send + Sync + 'static {
    fn list<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<Vec<ApiTokenSummary>, ApiTokenError>>;

    fn issue<'a>(
        &'a self,
        viewer: &'a Viewer,
        request: IssueApiTokenRequest,
    ) -> ComponentFuture<'a, Result<IssuedApiToken, ApiTokenError>>;

    fn revoke<'a>(
        &'a self,
        viewer: &'a Viewer,
        token_id: &'a str,
    ) -> ComponentFuture<'a, Result<(), ApiTokenError>>;

    fn max_expiry_days(&self) -> u32;

    fn token_issuance_paused_reason(&self) -> Option<&str>;
}

impl<S: ApiTokenService> ErasedApiTokenService for S {
    fn list<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<Vec<ApiTokenSummary>, ApiTokenError>> {
        Box::pin(ApiTokenService::list(self, viewer))
    }

    fn issue<'a>(
        &'a self,
        viewer: &'a Viewer,
        request: IssueApiTokenRequest,
    ) -> ComponentFuture<'a, Result<IssuedApiToken, ApiTokenError>> {
        Box::pin(ApiTokenService::issue(self, viewer, request))
    }

    fn revoke<'a>(
        &'a self,
        viewer: &'a Viewer,
        token_id: &'a str,
    ) -> ComponentFuture<'a, Result<(), ApiTokenError>> {
        Box::pin(ApiTokenService::revoke(self, viewer, token_id))
    }

    fn max_expiry_days(&self) -> u32 {
        ApiTokenService::max_expiry_days(self)
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        ApiTokenService::token_issuance_paused_reason(self)
    }
}

/// 抹除具体实现类型的 [`ApiTokenService`] 共享句柄，供 Panel 与页面组件持有。
#[derive(Clone)]
pub struct SharedApiTokenService(Arc<dyn ErasedApiTokenService>);

impl SharedApiTokenService {
    pub fn new(service: impl ApiTokenService) -> Self {
        Self(Arc::new(service))
    }

    pub async fn list(&self, viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        self.0.list(viewer).await
    }

    pub async fn issue(
        &self,
        viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        self.0.issue(viewer, request).await
    }

    pub async fn revoke(&self, viewer: &Viewer, token_id: &str) -> Result<(), ApiTokenError> {
        self.0.revoke(viewer, token_id).await
    }

    pub fn max_expiry_days(&self) -> u32 {
        self.0.max_expiry_days()
    }

    pub fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.0.token_issuance_paused_reason()
    }
}
