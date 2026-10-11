use crate::Identity;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type Check =
    dyn Fn(Arc<Identity>) -> Pin<Box<dyn Future<Output = Option<bool>> + Send>> + Send + Sync;

/// 认证 plugin 发布的认证记录复查。WebSocket 这类长连接上的授权检查经它看到升级之后的登出、撤销与凭据变更；
/// 复查结果 `None` 表示认证存储暂时不可用。
pub struct IdentityRevalidation {
    check: Box<Check>,
}

impl IdentityRevalidation {
    pub fn new<F, Fut>(check: F) -> Self
    where
        F: Fn(Arc<Identity>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<bool>> + Send + 'static,
    {
        Self {
            check: Box::new(move |identity| Box::pin(check(identity))),
        }
    }

    pub async fn still_valid(&self, identity: Arc<Identity>) -> Option<bool> {
        (self.check)(identity).await
    }
}
