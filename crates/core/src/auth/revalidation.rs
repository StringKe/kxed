use crate::{AppCtx, Identity, RequestContext};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type Check = dyn Fn(Arc<Identity>, Initiator) -> Pin<Box<dyn Future<Output = Option<bool>> + Send>>
    + Send
    + Sync;
type Bind = dyn Fn(&RequestContext, &Identity) -> Option<IdentityRevalidation> + Send + Sync;

/// 谁发起这次复查。客户端发来的消息算客户端活动，延长闲置期限；服务端推送只复查，后台标签页因此仍会被闲置登出。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Initiator {
    Client,
    Server,
}

/// 认证 plugin 发布的认证记录复查。WebSocket、SSE 这类长连接上的检查经它看到升级之后的登出、撤销与凭据变更；
/// 复查结果 `None` 表示认证存储暂时不可用。
pub struct IdentityRevalidation {
    check: Box<Check>,
    bind: Option<Box<Bind>>,
}

impl IdentityRevalidation {
    pub fn new<F, Fut>(check: F) -> Self
    where
        F: Fn(Arc<Identity>, Initiator) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<bool>> + Send + 'static,
    {
        Self {
            check: Box::new(move |identity, initiator| Box::pin(check(identity, initiator))),
            bind: None,
        }
    }

    /// 只允许应用安装的复查器决定是否使用握手请求中的凭据。
    #[doc(hidden)]
    pub fn with_request_binding(
        mut self,
        bind: impl Fn(&RequestContext, &Identity) -> Option<Self> + Send + Sync + 'static,
    ) -> Self {
        self.bind = Some(Box::new(bind));
        self
    }

    pub(crate) fn for_context(ctx: &AppCtx, identity: &Identity) -> Option<Arc<Self>> {
        let check = ctx.state::<Self>()?;
        if let (Some(bind), Some(request)) = (&check.bind, ctx.request_context()) {
            if let Some(scoped) = bind(request, identity) {
                return Some(Arc::new(scoped));
            }
        }
        Some(check)
    }

    pub async fn still_valid(&self, identity: Arc<Identity>, initiator: Initiator) -> Option<bool> {
        (self.check)(identity, initiator).await
    }
}
