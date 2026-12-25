//! `recent_auth = "15m"`：调用方要在这段时间内确认过密码。判定由认证 plugin 实现，core 只经这个 SPI 调用。

use kxed_core::{AppCtx, AppErr, Identity};
use std::time::Duration;

/// 认证 plugin 在 build 时以 `Arc<dyn RecentAuthVerifier>` 放进 AppState。
pub trait RecentAuthVerifier: Send + Sync + 'static {
    /// `confirmation` 是适配器从传输里取出的确认 token；不成立时返回 403 `auth_password_confirmation_required`。
    fn verify(
        &self,
        ctx: &AppCtx,
        who: &Identity,
        confirmation: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr>;
}

/// HTTP 适配器读这个请求头放进 `CallMeta::confirmation`；认证 plugin 的路由 layer 读同一个头。
pub const CONFIRMATION_HEADER: &str = "x-password-confirmation";

pub(super) fn not_registered() -> AppErr {
    AppErr::wiring(
        "a procedure declares recent_auth, but no plugin registers a RecentAuthVerifier; register AuthPlugin",
    )
}

/// 启动期核对：声明了 `recent_auth` 的对外 procedure 必须有判定实现。
pub fn verify_recent_auth(registered: bool) -> Result<(), String> {
    if registered {
        return Ok(());
    }
    match crate::procedure::procedures()
        .map(|registration| registration.descriptor)
        .find(|descriptor| descriptor.recent_auth.is_some())
    {
        Some(descriptor) => Err(format!(
            "procedure `{}` ({}) declares recent_auth, but no plugin registers a RecentAuthVerifier; register AuthPlugin",
            descriptor.name, descriptor.source
        )),
        None => Ok(()),
    }
}
