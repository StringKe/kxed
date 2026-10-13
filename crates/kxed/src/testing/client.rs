use super::{http, TestApp, TestResponse};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ORIGIN};
use reqwest::{Method, RequestBuilder};
use serde::Serialize;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

/// 指向 `TestApp` 公网 HTTP 端口的客户端：匿名、带 bearer token 或带 cookie 的会话三种来源，请求写法相同。
#[derive(Clone)]
pub struct TestClient {
    client: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl TestClient {
    pub fn get(&self, path: &str) -> TestRequest {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> TestRequest {
        self.request(Method::POST, path)
    }

    pub fn put(&self, path: &str) -> TestRequest {
        self.request(Method::PUT, path)
    }

    pub fn patch(&self, path: &str) -> TestRequest {
        self.request(Method::PATCH, path)
    }

    pub fn delete(&self, path: &str) -> TestRequest {
        self.request(Method::DELETE, path)
    }

    /// 带 `Accept: application/json` 的 GET，校验失败与错误响应因此按 JSON 返回。
    pub fn get_json(&self, path: &str) -> TestRequest {
        self.get(path).accept_json()
    }

    pub fn post_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.post(path).accept_json().json(body)
    }

    pub fn put_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.put(path).accept_json().json(body)
    }

    pub fn patch_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.patch(path).accept_json().json(body)
    }

    pub fn delete_json(&self, path: &str) -> TestRequest {
        self.delete(path).accept_json()
    }

    pub fn request(&self, method: Method, path: &str) -> TestRequest {
        let builder = self.client.request(method, format!("{}{path}", self.base));
        TestRequest {
            builder: match &self.token {
                Some(token) => builder.bearer_auth(token),
                None => builder,
            },
        }
    }
}

/// 一次待发送的请求，`.await` 后得到读完响应体的 [`TestResponse`]；连接失败直接 panic。
#[must_use = "a TestRequest does nothing until it is awaited"]
pub struct TestRequest {
    builder: RequestBuilder,
}

impl TestRequest {
    pub fn header(self, name: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.with(|builder| builder.header(name.as_ref(), value.as_ref()))
    }

    pub fn bearer_auth(self, token: impl std::fmt::Display) -> Self {
        self.with(|builder| builder.bearer_auth(token))
    }

    pub fn json(self, body: &impl Serialize) -> Self {
        self.with(|builder| builder.json(body))
    }

    pub fn body(self, body: impl Into<reqwest::Body>) -> Self {
        self.with(|builder| builder.body(body))
    }

    /// 上面没有列出的 `reqwest` 选项（单请求超时、basic auth 等）在这里直接改底层 builder；查询串直接写进 path。
    pub fn with(self, change: impl FnOnce(RequestBuilder) -> RequestBuilder) -> Self {
        Self {
            builder: change(self.builder),
        }
    }

    fn accept_json(self) -> Self {
        self.header(ACCEPT.as_str(), "application/json")
    }
}

impl IntoFuture for TestRequest {
    type Output = TestResponse;
    type IntoFuture = Pin<Box<dyn Future<Output = TestResponse> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let response = self.builder.send().await;
            let response = response
                .unwrap_or_else(|error| panic!("the test request got no response: {error}"));
            TestResponse::read(response).await
        })
    }
}

impl TestApp {
    pub fn get_json(&self, path: &str) -> TestRequest {
        self.anonymous().get_json(path)
    }

    pub fn post_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.anonymous().post_json(path, body)
    }

    pub fn put_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.anonymous().put_json(path, body)
    }

    pub fn patch_json(&self, path: &str, body: &impl Serialize) -> TestRequest {
        self.anonymous().patch_json(path, body)
    }

    pub fn delete_json(&self, path: &str) -> TestRequest {
        self.anonymous().delete_json(path)
    }

    /// 每个请求都带 `Authorization: Bearer <token>`，token 由测试自己签发或故意写错。
    pub fn with_token(&self, token: impl Into<String>) -> TestClient {
        TestClient {
            token: Some(token.into()),
            ..self.anonymous()
        }
    }

    /// 自带 cookie 存储的独立客户端：登录响应设置的 session cookie 在后续请求里带上，每个请求补上本应用的同源 `Origin`，
    /// 注册了 SecurityPlugin 时带 cookie 的写请求因此通过同源检查；两个会话客户端互不共享 cookie。
    pub fn session_client(&self) -> TestClient {
        let mut headers = HeaderMap::new();
        let origin = format!("http://{}", self.running.http_addr());
        let origin =
            HeaderValue::from_str(&origin).expect("a socket address is a valid header value");
        headers.insert(ORIGIN, origin);
        let client = http::builder()
            .cookie_store(true)
            .default_headers(headers)
            .build()
            .expect("the test HTTP client builds");
        TestClient {
            client,
            ..self.anonymous()
        }
    }

    pub(super) fn anonymous(&self) -> TestClient {
        TestClient {
            client: self.client.clone(),
            base: self.url(""),
            token: None,
        }
    }
}
