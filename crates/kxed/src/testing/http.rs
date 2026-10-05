use super::TestApp;
use crate::Result;
use reqwest::{Method, RequestBuilder};
use tokio::net::TcpStream;

/// 只连 loopback：不读代理环境变量，否则开发机上的 `HTTP_PROXY` 会把测试请求送出本机。
pub(super) fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().no_proxy().build()?)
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

    /// 连到业务 TCP 端口；应用没有注册 TCP handler 时端口未绑定，返回错误。
    pub async fn tcp(&self) -> std::io::Result<TcpStream> {
        let addr = self.running.tcp_addr().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotConnected,
                "the application has no business TCP listener",
            )
        })?;
        TcpStream::connect(addr).await
    }
}
