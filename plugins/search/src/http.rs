use crate::SearchError;
use reqwest::{header, Method, RequestBuilder};
#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "meilisearch"
))]
use serde::Serialize;
use std::time::Duration;
#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
use {reqwest::StatusCode, serde::de::DeserializeOwned};

/// 外部引擎的 HTTP 接入。连接串与凭据只在构造时解析，错误与日志只保留操作名和状态码。
#[derive(Clone)]
pub(crate) struct HttpClient {
    client: reqwest::Client,
    base: reqwest::Url,
    auth: Option<header::HeaderValue>,
    engine: &'static str,
}

/// 引擎回包的状态分类，调用方据此区分可重试、版本冲突与永久失败。回包原文只有 ES 与 Lake 用来区分错误种类。
#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
#[derive(Debug)]
pub(crate) enum Reply<T> {
    Ok(T),
    NotFound,
    Conflict,
    Status(
        StatusCode,
        #[cfg(any(feature = "elasticsearch", feature = "opensearch", feature = "lake"))] String,
    ),
}

impl HttpClient {
    /// `base` 不含凭据时 `auth` 可为空；URL 中的 user:password 被移到 Basic 认证头，不出现在请求路径与日志里。
    pub(crate) fn new(
        engine: &'static str,
        base: &str,
        auth: Option<Auth>,
        timeout: Duration,
    ) -> Result<Self, SearchError> {
        let mut base = reqwest::Url::parse(base)
            .map_err(|_| SearchError::invalid(format!("{engine} url is not a valid URL")))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(SearchError::invalid(format!(
                "{engine} url must use http or https"
            )));
        }
        let from_url = (!base.username().is_empty()).then(|| Auth::Basic {
            user: base.username().to_owned(),
            password: base.password().unwrap_or_default().to_owned(),
        });
        let _ = base.set_username("");
        let _ = base.set_password(None);
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let auth = auth
            .or(from_url)
            .map(|auth| auth.header())
            .transpose()
            .map_err(|_| {
                SearchError::invalid(format!("{engine} credentials are not valid header text"))
            })?;
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| SearchError::Engine(format!("{engine} client could not be built")))?;
        Ok(Self {
            client,
            base,
            auth,
            engine,
        })
    }

    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "clickhouse"
    ))]
    pub(crate) fn engine(&self) -> &'static str {
        self.engine
    }

    pub(crate) fn request(
        &self,
        method: Method,
        path: &str,
    ) -> Result<RequestBuilder, SearchError> {
        let url = self
            .base
            .join(path.trim_start_matches('/'))
            .map_err(|_| SearchError::invalid(format!("{} path is not valid", self.engine)))?;
        let mut builder = self.client.request(method, url);
        if let Some(auth) = &self.auth {
            builder = builder.header(header::AUTHORIZATION, auth.clone());
        }
        Ok(builder)
    }

    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "meilisearch"
    ))]
    pub(crate) async fn json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        let mut builder = self.request(method, path)?;
        if let Some(body) = body {
            builder = builder.json(body);
        }
        self.send(builder, operation).await
    }

    /// 以调用方构造好的请求发送，供 NDJSON bulk、带专用认证头与查询参数的请求使用。
    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "typesense",
        feature = "lake"
    ))]
    pub(crate) async fn raw<T: DeserializeOwned>(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        self.send(builder, operation).await
    }

    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "meilisearch",
        feature = "typesense",
        feature = "lake"
    ))]
    async fn send<T: DeserializeOwned>(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        let response = builder.send().await.map_err(|error| {
            static GATE: crate::log_gate::LogGate = crate::log_gate::LogGate::new();
            if let Some(suppressed) = GATE.admit() {
                tracing::warn!(
                    engine = self.engine,
                    operation,
                    timeout = error.is_timeout(),
                    connect = error.is_connect(),
                    suppressed,
                    "search engine request failed"
                );
            }
            SearchError::Unavailable
        })?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        if status.is_success() {
            return serde_json::from_str(if text.is_empty() { "null" } else { &text })
                .map(Reply::Ok)
                .map_err(|_| self.failure(operation, status));
        }
        static AUTH_GATE: crate::log_gate::LogGate = crate::log_gate::LogGate::new();
        static REJECT_GATE: crate::log_gate::LogGate = crate::log_gate::LogGate::new();
        if is_auth_failure(status) {
            if let Some(suppressed) = AUTH_GATE.admit() {
                tracing::error!(
                    engine = self.engine,
                    operation,
                    status = status.as_u16(),
                    suppressed,
                    "search engine rejected the credentials, check the engine auth configuration"
                );
            }
        } else if let Some(suppressed) = REJECT_GATE.admit() {
            tracing::warn!(
                engine = self.engine,
                operation,
                status = status.as_u16(),
                suppressed,
                "search engine rejected a request"
            );
        }
        #[cfg(feature = "typesense")]
        if self.engine == "typesense" && crate::typesense::out_of_resource(status, &text) {
            return Err(SearchError::Unavailable);
        }
        #[cfg(any(feature = "elasticsearch", feature = "opensearch", feature = "lake"))]
        let other = Reply::Status(status, text);
        #[cfg(not(any(feature = "elasticsearch", feature = "opensearch", feature = "lake")))]
        let other = Reply::Status(status);
        Ok(match status {
            StatusCode::NOT_FOUND => Reply::NotFound,
            StatusCode::CONFLICT => Reply::Conflict,
            _ => other,
        })
    }

    /// 5xx、429、408 以及 401/403 映射为 `Unavailable`；其余状态按引擎错误返回，不附回包原文。
    /// 凭据错误重试才可能恢复（更换凭据或授权后），不能消耗 sync 的 `max_attempts` 把行送进 dead letter。
    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "meilisearch",
        feature = "typesense",
        feature = "lake"
    ))]
    pub(crate) fn status_error(&self, operation: &'static str, status: StatusCode) -> SearchError {
        if status.is_server_error()
            || status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::REQUEST_TIMEOUT
            || is_auth_failure(status)
        {
            SearchError::Unavailable
        } else {
            self.failure(operation, status)
        }
    }

    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "meilisearch",
        feature = "typesense",
        feature = "lake"
    ))]
    fn failure(&self, operation: &'static str, status: StatusCode) -> SearchError {
        SearchError::Engine(format!(
            "{} {operation} returned {}",
            self.engine,
            status.as_u16()
        ))
    }
}

#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "meilisearch",
    feature = "typesense"
))]
impl<T> Reply<T> {
    /// 只接受成功回包；`NotFound`、`Conflict` 与其他状态都按 `status_error` 归类。
    pub(crate) fn ok(self, client: &HttpClient, operation: &'static str) -> Result<T, SearchError> {
        match self {
            Self::Ok(value) => Ok(value),
            Self::NotFound => Err(client.status_error(operation, StatusCode::NOT_FOUND)),
            Self::Conflict => Err(client.status_error(operation, StatusCode::CONFLICT)),
            Self::Status(status, ..) => Err(client.status_error(operation, status)),
        }
    }
}

#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
pub(crate) fn is_auth_failure(status: StatusCode) -> bool {
    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
}

/// 索引名前缀只允许 ASCII 字母、数字、`-` 与 `_`，Meilisearch uid 与 Typesense collection 名都接受。
#[cfg(any(feature = "meilisearch", feature = "typesense"))]
pub(crate) fn index_prefix(engine: &str, prefix: String) -> Result<String, SearchError> {
    let valid = prefix.len() <= 64
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if valid {
        Ok(prefix)
    } else {
        Err(SearchError::invalid(format!(
            "{engine} index_prefix must be at most 64 bytes of [A-Za-z0-9_-]"
        )))
    }
}

#[derive(Clone)]
pub(crate) enum Auth {
    Basic {
        user: String,
        password: String,
    },
    #[cfg(any(
        feature = "elasticsearch",
        feature = "opensearch",
        feature = "meilisearch",
        feature = "lake"
    ))]
    Bearer(String),
    /// 以原样的头值发送，例如 Elasticsearch 的 `ApiKey <base64>`。
    #[cfg(any(feature = "elasticsearch", feature = "opensearch"))]
    Header(String),
}

impl Auth {
    fn header(self) -> Result<header::HeaderValue, header::InvalidHeaderValue> {
        let value = match self {
            Self::Basic { user, password } => {
                use base64::Engine as _;
                let token =
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
                format!("Basic {token}")
            }
            #[cfg(any(
                feature = "elasticsearch",
                feature = "opensearch",
                feature = "meilisearch",
                feature = "lake"
            ))]
            Self::Bearer(token) => format!("Bearer {token}"),
            #[cfg(any(feature = "elasticsearch", feature = "opensearch"))]
            Self::Header(value) => value,
        };
        let mut value = header::HeaderValue::from_str(&value)?;
        value.set_sensitive(true);
        Ok(value)
    }
}
