use super::{http, TestApp, TestResponse};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, ORIGIN};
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
    headers: HeaderMap,
}

macro_rules! request_shortcuts {
    () => {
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
    };
}

impl TestClient {
    request_shortcuts!();

    pub(super) fn new(client: reqwest::Client, base: String, token: Option<String>) -> Self {
        Self {
            client,
            base,
            token,
            headers: HeaderMap::new(),
        }
    }

    /// 之后每个请求都带 `Authorization: Bearer <token>`，token 由测试自己签发或故意写错；与 `TestRequest::with_token` 同名。
    pub fn with_token(mut self, token: impl std::fmt::Display) -> Self {
        self.headers.remove(AUTHORIZATION);
        self.token = Some(token.to_string());
        self
    }

    /// 之后每个请求都附带该默认请求头（如 `Accept-Language`、`x-kxed-api`）；单次请求的 `.header(..)` 可覆盖。
    #[track_caller]
    pub fn with_header(mut self, name: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        let header_name = HeaderName::from_bytes(name.as_ref().as_bytes())
            .unwrap_or_else(|err| panic!("invalid test header name {:?}: {err}", name.as_ref()));
        let header_value = HeaderValue::from_str(value.as_ref())
            .unwrap_or_else(|err| panic!("invalid test header value {:?}: {err}", value.as_ref()));
        if header_name == AUTHORIZATION {
            self.token = None;
        }
        self.headers.insert(header_name, header_value);
        self
    }

    pub fn request(&self, method: Method, path: &str) -> TestRequest {
        let builder = self.client.request(method, format!("{}{path}", self.base));
        TestRequest {
            builder,
            default_token: self.token.clone(),
            defaults: self.headers.clone(),
        }
    }
}

/// 一次待发送的请求，`.await` 后得到读完响应体的 [`TestResponse`]；连接失败直接 panic。
#[must_use = "a TestRequest does nothing until it is awaited"]
pub struct TestRequest {
    builder: RequestBuilder,
    default_token: Option<String>,
    defaults: HeaderMap,
}

impl TestRequest {
    pub fn header(self, name: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        self.with(|builder| builder.header(name.as_ref(), value.as_ref()))
    }

    /// `Authorization: Bearer <token>`；出站请求 `HttpRequest::with_token` 同名。
    pub fn with_token(self, token: impl std::fmt::Display) -> Self {
        self.with(|builder| builder.bearer_auth(token))
    }

    pub fn with_basic_auth(self, username: &str, password: &str) -> Self {
        self.with(|builder| builder.basic_auth(username, Some(password)))
    }

    /// 设置 `Idempotency-Key` 请求头，供测试 `#[mutation(idempotent)]` 与幂等路由去重。
    pub fn idempotency_key(self, key: impl AsRef<str>) -> Self {
        self.header("idempotency-key", key)
    }

    pub fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
        self.with(|builder| builder.query(query))
    }

    pub fn json(self, body: &impl Serialize) -> Self {
        self.with(|builder| builder.json(body))
    }

    /// 表单请求体，`Content-Type: application/x-www-form-urlencoded`。
    pub fn form<T: Serialize + ?Sized>(self, body: &T) -> Self {
        self.with(|builder| builder.form(body))
    }

    pub fn body(self, body: impl Into<reqwest::Body>) -> Self {
        self.with(|builder| builder.body(body))
    }

    /// 上面没有列出的 `reqwest` 选项（如单请求超时）在这里直接改底层 builder。
    pub fn with(self, change: impl FnOnce(RequestBuilder) -> RequestBuilder) -> Self {
        Self {
            builder: change(self.builder),
            default_token: self.default_token,
            defaults: self.defaults,
        }
    }

    /// 发出请求但不读响应体，SSE 这类流式响应用它逐块读；普通请求直接 `.await`。
    pub async fn send(self) -> reqwest::Response {
        let (client, built) = self.builder.build_split();
        let mut request =
            built.unwrap_or_else(|error| panic!("the test request is invalid: {error}"));
        if let Some(token) = &self.default_token {
            if !request.headers().contains_key(AUTHORIZATION) {
                let value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .unwrap_or_else(|error| panic!("invalid test bearer token: {error}"));
                request.headers_mut().insert(AUTHORIZATION, value);
            }
        }
        for (name, value) in &self.defaults {
            if !request.headers().contains_key(name) {
                request.headers_mut().insert(name.clone(), value.clone());
            }
        }
        let response = client.execute(request).await;
        response.unwrap_or_else(|error| panic!("the test request got no response: {error}"))
    }

    fn accept_json(self) -> Self {
        self.header(ACCEPT.as_str(), "application/json")
    }
}

impl IntoFuture for TestRequest {
    type Output = TestResponse;
    type IntoFuture = Pin<Box<dyn Future<Output = TestResponse> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move { TestResponse::read(self.send().await).await })
    }
}

impl TestApp {
    request_shortcuts!();

    /// 自带 cookie 存储的独立客户端：登录响应设置的 session cookie 在后续请求里带上，每个请求补上本应用的同源 `Origin`，注册了 SecurityPlugin 时带 cookie 的写请求因此通过同源检查；两个会话客户端互不共享 cookie。
    pub fn session_client(&self) -> TestClient {
        self.session_client_with(None)
    }

    /// `cookie` 放进 cookie 罐而不写成请求头：带了 `Cookie` 头时 reqwest 不再附加罐里服务端后设的 cookie。
    pub(super) fn session_client_with(&self, cookie: Option<&str>) -> TestClient {
        let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
        if let Some(cookie) = cookie {
            let url = self.url("").parse().expect("the TestApp URL parses");
            jar.add_cookie_str(cookie, &url);
        }
        let mut headers = HeaderMap::new();
        let origin = format!("http://{}", self.running.http_addr());
        let origin =
            HeaderValue::from_str(&origin).expect("a socket address is a valid header value");
        headers.insert(ORIGIN, origin);
        let client = http::builder()
            .cookie_provider(jar)
            .default_headers(headers)
            .build()
            .expect("the test HTTP client builds");
        TestClient::new(client, self.url(""), None)
    }
}
