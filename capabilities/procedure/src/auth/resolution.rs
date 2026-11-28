use super::Credential;
use kxed_core::access::Initiator;
use kxed_core::{AppErr, Identity};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type Resolve = dyn Fn(Credential, Initiator) -> Pin<Box<dyn Future<Output = Result<Identity, AppErr>> + Send>>
    + Send
    + Sync;

/// 将凭据解析为已验证身份：认证插件发布读存储的实现，桌面远程模式发布快照实现。
/// 凭据与存储记录的 guard、subject、tenant 不匹配、记录已撤销或成员资格已解除时返回 401，存储不可用时返回 503。
pub struct IdentityResolution {
    resolve: Box<Resolve>,
}

impl IdentityResolution {
    /// 使用异步凭据核验闭包创建 [`IdentityResolution`]。
    pub fn new<F, Fut>(resolve: F) -> Self
    where
        F: Fn(Credential, Initiator) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Identity, AppErr>> + Send + 'static,
    {
        Self {
            resolve: Box::new(move |credential, initiator| {
                Box::pin(resolve(credential, initiator))
            }),
        }
    }

    /// 核验凭据并返回已验证的身份。
    pub async fn resolve(
        &self,
        credential: Credential,
        initiator: Initiator,
    ) -> Result<Arc<Identity>, AppErr> {
        (self.resolve)(credential, initiator).await.map(Arc::new)
    }
}

type ResolveBearer = dyn Fn(Arc<str>) -> Pin<Box<dyn Future<Output = Result<Arc<Identity>, AppErr>> + Send>>
    + Send
    + Sync;

/// 适配器在握手或首帧取得 Bearer token 后换取身份，与 HTTP `Authorization: Bearer` 共用同一认证实现。
pub struct BearerResolution {
    resolve: Box<ResolveBearer>,
}

impl BearerResolution {
    /// 使用异步 Bearer token 解析闭包创建 [`BearerResolution`]。
    pub fn new<F, Fut>(resolve: F) -> Self
    where
        F: Fn(Arc<str>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Arc<Identity>, AppErr>> + Send + 'static,
    {
        Self {
            resolve: Box::new(move |token| Box::pin(resolve(token))),
        }
    }

    /// 解析 Bearer token 并返回已验证的身份。
    pub async fn resolve(&self, token: Arc<str>) -> Result<Arc<Identity>, AppErr> {
        (self.resolve)(token).await
    }
}
