use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_core::http::HeaderMap;
use std::future::Future;

/// 出 HTML 前交给 [`SiteMountHtmlHook`] 的请求快照：规范化主机名（不含端口）、原始请求路径、请求头与站点 HTML。
pub struct SiteMountHtmlRequest {
    pub host: String,
    pub path: String,
    pub headers: HeaderMap,
    pub html: String,
}

/// 出 HTML 前回调应用替换页面占位；返回改后的 HTML，出错时该次请求按错误响应返回。
pub trait SiteMountHtmlHook: Send + Sync + 'static {
    fn render<'a>(&'a self, request: SiteMountHtmlRequest)
    -> BoxFuture<'a, Result<String, AppErr>>;
}

impl<F, Fut> SiteMountHtmlHook for F
where
    F: Fn(SiteMountHtmlRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String, AppErr>> + Send + 'static,
{
    fn render<'a>(
        &'a self,
        request: SiteMountHtmlRequest,
    ) -> BoxFuture<'a, Result<String, AppErr>> {
        Box::pin(self(request))
    }
}
