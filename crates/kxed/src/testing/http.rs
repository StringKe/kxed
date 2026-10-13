use super::TestApp;
use crate::Result;
use reqwest::{Method, RequestBuilder};

/// 只连 loopback：不读代理环境变量，否则开发机上的 `HTTP_PROXY` 会把测试请求送出本机。
pub(super) fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().no_proxy()
}

pub(super) fn client() -> Result<reqwest::Client> {
    Ok(builder().build()?)
}

impl TestApp {
    /// 公网 HTTP 端口上的完整 URL，`path` 以 `/` 开头。
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.running.http_addr())
    }

    pub fn get(&self, path: &str) -> RequestBuilder {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> RequestBuilder {
        self.request(Method::POST, path)
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client.request(method, self.url(path))
    }
}
