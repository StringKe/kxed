use crate::search::SearchError;
use reqwest::{header, Method, RequestBuilder};
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch"
))]
use serde::Serialize;
use std::time::Duration;
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
use {reqwest::StatusCode, serde::de::DeserializeOwned};

mod auth;
mod transport;
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense"
))]
mod version;

#[cfg(any(feature = "search-meilisearch", feature = "search-typesense"))]
pub(crate) use auth::index_prefix;
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
pub(crate) use auth::is_auth_failure;
pub(crate) use auth::Auth;
#[cfg(feature = "analytics-clickhouse")]
pub(crate) use transport::MAX_REPLY_BYTES;

/// 外部引擎 HTTP 客户端：在构造阶段解析连接串与凭据，错误与日志仅保留操作名和状态码。
#[derive(Clone)]
pub(crate) struct HttpClient {
    client: reqwest::Client,
    base: reqwest::Url,
    auth: Option<header::HeaderValue>,
    engine: &'static str,
}

/// 引擎响应状态分类，供调用方区分可重试故障、版本冲突与确定性错误。
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
#[derive(Debug)]
pub(crate) enum Reply<T> {
    Ok(T),
    NotFound,
    Conflict,
    Status(
        StatusCode,
        #[cfg(any(
            feature = "search-elasticsearch",
            feature = "search-opensearch",
            feature = "analytics-lake"
        ))]
        String,
    ),
}

impl HttpClient {
    /// 构造引擎客户端；URL 内嵌的 `user:password` 会被移入 Basic 认证头并从请求地址中剥离。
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
        let from_url = Auth::from_url(engine, &mut base)?;
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let auth = auth
            .or(from_url)
            .map(Auth::header)
            .transpose()
            .map_err(|_| {
                SearchError::invalid(format!("{engine} credentials are not valid header text"))
            })?;
        let options = kxed_runtime::http_client::OutboundHttpOptions::default()
            .with_timeout(timeout)
            .with_connect_timeout(timeout);
        let client = kxed_runtime::http_client::build_client(&options)
            .map_err(|_| SearchError::Engine(format!("{engine} client could not be built")))?;
        Ok(Self {
            client,
            base,
            auth,
            engine,
        })
    }

    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "analytics-clickhouse"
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
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch"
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

    /// 发送调用方预组装的请求（用于 NDJSON bulk、专用认证头与查询参数请求）。
    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-typesense",
        feature = "analytics-lake"
    ))]
    pub(crate) async fn raw<T: DeserializeOwned>(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        self.send(builder, operation).await
    }

    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "search-typesense",
        feature = "analytics-lake"
    ))]
    async fn send<T: DeserializeOwned>(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        let (status, text) = self.text(builder, operation).await?;
        if status.is_success() {
            return serde_json::from_str(if text.is_empty() { "null" } else { &text })
                .map(Reply::Ok)
                .map_err(|_| self.failure(operation, status));
        }
        #[cfg(feature = "search-typesense")]
        if self.engine == "typesense" && crate::search::typesense::out_of_resource(status, &text) {
            return Err(SearchError::Unavailable);
        }
        #[cfg(any(
            feature = "search-elasticsearch",
            feature = "search-opensearch",
            feature = "analytics-lake"
        ))]
        let other = Reply::Status(status, text);
        #[cfg(not(any(
            feature = "search-elasticsearch",
            feature = "search-opensearch",
            feature = "analytics-lake"
        )))]
        let other = Reply::Status(status);
        Ok(match status {
            StatusCode::NOT_FOUND => Reply::NotFound,
            StatusCode::CONFLICT => Reply::Conflict,
            _ => other,
        })
    }

    /// 5xx、429、408 与 401/403 统一映射为 `Unavailable`，避免凭据轮换前耗尽重试次数进入 dead letter。
    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "search-typesense",
        feature = "analytics-lake"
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
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "search-typesense",
        feature = "analytics-lake"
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
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense"
))]
impl<T> Reply<T> {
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
    feature = "analytics-clickhouse",
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense"
))]
pub(crate) fn validate_http_url(
    namespace: &'static str,
    engine: &'static str,
    url: &str,
    required: bool,
) -> Result<(), kxed_core::ConfigError> {
    const MAX_URL_BYTES: u64 = 8_192;
    let section = |message: String| kxed_core::ConfigError::Section { namespace, message };
    if url.is_empty() {
        return if required {
            Err(section(format!(
                "{engine}.url is required when engine = {engine}"
            )))
        } else {
            Ok(())
        };
    }
    let valid = url.len() as u64 <= MAX_URL_BYTES
        && url.trim() == url
        && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        && (url.starts_with("http://") || url.starts_with("https://"));
    if valid {
        Ok(())
    } else {
        Err(section(format!(
            "{engine}.url must be an http or https URL of at most {MAX_URL_BYTES} bytes"
        )))
    }
}

#[cfg(all(
    test,
    any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-typesense",
        feature = "analytics-lake"
    )
))]
mod tests;
