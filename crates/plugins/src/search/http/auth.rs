use crate::search::SearchError;
use reqwest::header;
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
use reqwest::StatusCode;

#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
pub(crate) fn is_auth_failure(status: StatusCode) -> bool {
    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
}

/// 索引名前缀仅允许 ASCII 字母、数字、`-` 与 `_`，适配 Meilisearch uid 与 Typesense collection 名。
#[cfg(any(feature = "search-meilisearch", feature = "search-typesense"))]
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
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "analytics-lake"
    ))]
    Bearer(String),
    /// 直接作为 `Authorization` 头值发送（如 Elasticsearch 的 `ApiKey <base64>`）。
    #[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
    Header(String),
}

impl Auth {
    pub(super) fn from_url(
        engine: &'static str,
        base: &mut reqwest::Url,
    ) -> Result<Option<Self>, SearchError> {
        let decode = |part: &str| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .map(|decoded| decoded.into_owned())
                .map_err(|_| {
                    SearchError::invalid(format!("{engine} url credentials must be valid UTF-8"))
                })
        };
        let extracted = if base.username().is_empty() {
            None
        } else {
            Some(Self::Basic {
                user: decode(base.username())?,
                password: decode(base.password().unwrap_or_default())?,
            })
        };
        let _ = base.set_username("");
        let _ = base.set_password(None);
        Ok(extracted)
    }

    pub(super) fn header(self) -> Result<header::HeaderValue, header::InvalidHeaderValue> {
        let value = match self {
            Self::Basic { user, password } => {
                use base64::Engine as _;
                let token =
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
                format!("Basic {token}")
            }
            #[cfg(any(
                feature = "search-elasticsearch",
                feature = "search-opensearch",
                feature = "search-meilisearch",
                feature = "analytics-lake"
            ))]
            Self::Bearer(token) => format!("Bearer {token}"),
            #[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
            Self::Header(value) => value,
        };
        let mut value = header::HeaderValue::from_str(&value)?;
        value.set_sensitive(true);
        Ok(value)
    }
}
