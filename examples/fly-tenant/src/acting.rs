//! 用例里以某个登录身份调用 procedure：与 Livecell 页面回调一样，身份写进请求上下文，`ctx.call` 按它走完整流水线。

use kxed::http::RequestContext;
use kxed::identity::{GuardName, Identity};
use kxed::prelude::AppCtx;
use std::sync::Arc;

pub fn acting(app: &AppCtx, guard: &str, subject: &str, tenant: &str) -> AppCtx {
    let request = RequestContext::new("fly-tenant-test", app.app_state());
    let identity = Identity::new(GuardName::new(guard).unwrap(), subject, "test")
        .and_then(|identity| identity.with_tenant(tenant))
        .unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}
