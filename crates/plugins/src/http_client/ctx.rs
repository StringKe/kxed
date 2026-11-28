use crate::http_client::HttpClient;
use kxed_core::{AppCtx, AppErr};

/// 从任何带 `AppCtx` 的上下文取绑定当前请求的 [`HttpClient`]；没有安装 `HttpClientPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxHttp {
    fn http(&self) -> Result<HttpClient, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxHttp for C {
    #[track_caller]
    fn http(&self) -> Result<HttpClient, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<HttpClient>()?.scoped(ctx))
    }
}
