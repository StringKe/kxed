use super::{TestApp, TestClient, TestRequest};
use crate::Result;
use reqwest::Method;

/// 只连 loopback：不读代理环境变量，否则开发机上的 `HTTP_PROXY` 会把测试请求送出本机。
/// 不跟随重定向，`assert_redirect` 才看得到 handler 返回的 3xx。
pub(super) fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
}

pub(super) fn client() -> Result<reqwest::Client> {
    Ok(builder().build()?)
}

/// 匿名请求：与 [`TestClient`] 同一组方法，`.await` 后得到可断言的 `TestResponse`。
impl TestApp {
    /// 公网 HTTP 端口上的完整 URL，`path` 以 `/` 开头。
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.running.http_addr())
    }

    pub fn request(&self, method: Method, path: &str) -> TestRequest {
        self.client().request(method, path)
    }

    /// 不带凭据、与 `app.get` 同一连接池的客户端，要把匿名请求交给接收 `TestClient` 的辅助函数时用它。
    pub fn client(&self) -> TestClient {
        TestClient::new(self.client.clone(), self.url(""), None)
    }
}
