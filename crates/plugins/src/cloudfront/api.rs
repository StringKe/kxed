use super::error::{CloudFrontError, CloudFrontErrorKind as Kind};
use super::xml::{self, Node};
use super::CloudFrontClient;
use reqwest::Method;
use std::time::Duration;

const API_PREFIX: &str = "/2020-05-31";
pub(super) const DEFAULT_BASE_URL: &str = "https://cloudfront.amazonaws.com";
const MAX_ATTEMPTS: u32 = 4;

pub(super) struct Reply {
    pub(super) etag: Option<String>,
    pub(super) body: String,
}

impl Reply {
    pub(super) fn node(&self) -> Result<Node, CloudFrontError> {
        xml::parse(&self.body)
    }
}

pub(super) struct Call<'a> {
    pub(super) method: Method,
    pub(super) path: &'a str,
    pub(super) query: &'a [(&'a str, &'a str)],
    pub(super) if_match: Option<&'a str>,
    pub(super) body: Option<String>,
    pub(super) op: &'a str,
}

impl CloudFrontClient {
    /// 发一次签名请求；限流与 5xx 按指数退避重试，其余错误原样分类返回。
    pub(super) async fn call(&self, call: Call<'_>) -> Result<Reply, CloudFrontError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self.call_once(&call).await {
                Err(error) if attempt < MAX_ATTEMPTS && retryable(&error) => {
                    tokio::time::sleep(self.retry_base * 2u32.pow(attempt - 1)).await;
                }
                other => return other,
            }
        }
    }

    async fn call_once(&self, call: &Call<'_>) -> Result<Reply, CloudFrontError> {
        let base = self.api_base_url.trim_end_matches('/');
        let mut url =
            url::Url::parse(&format!("{base}{API_PREFIX}{}", call.path)).map_err(|e| {
                CloudFrontError::new(Kind::Invalid, format!("invalid CloudFront URL: {e}"))
            })?;
        if !call.query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(call.query.iter().copied());
        }
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if call.body.is_some() {
            headers.push(("content-type", "application/xml"));
        }
        if let Some(etag) = call.if_match {
            headers.push(("if-match", etag));
        }
        let response = self
            .signer
            .request(
                &self.http,
                call.method.clone(),
                url.as_str(),
                &headers,
                call.body
                    .clone()
                    .map(String::into_bytes)
                    .unwrap_or_default(),
            )?
            .send()
            .await
            .map_err(|e| {
                CloudFrontError::new(
                    Kind::Unavailable,
                    format!("CloudFront {} request failed: {e}", call.op),
                )
            })?;
        let status = response.status().as_u16();
        let etag = response
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await.map_err(|e| {
            CloudFrontError::new(
                Kind::Unavailable,
                format!("CloudFront {} body read failed: {e}", call.op),
            )
        })?;
        if (200..300).contains(&status) {
            return Ok(Reply { etag, body });
        }
        Err(classify(call.op, status, &body))
    }
}

fn retryable(error: &CloudFrontError) -> bool {
    matches!(error.kind(), Kind::RateLimited | Kind::Unavailable)
}

pub(super) fn classify(op: &str, status: u16, body: &str) -> CloudFrontError {
    let parsed = xml::parse(body).ok();
    let error = parsed.as_ref().and_then(|root| root.child("Error"));
    let code = error.and_then(|e| e.text_of("Code"));
    let message = error.and_then(|e| e.text_of("Message")).unwrap_or_default();
    let request_id = parsed.as_ref().and_then(|root| root.text_of("RequestId"));
    let kind = match (status, code.as_deref()) {
        (_, Some("Throttling" | "ThrottlingException" | "TooManyRequestsException")) | (429, _) => {
            Kind::RateLimited
        }
        (
            _,
            Some(
                "PreconditionFailed"
                | "CNAMEAlreadyExists"
                | "EntityAlreadyExists"
                | "InvalidAssociation"
                | "ResourceNotDisabled"
                | "ResourceInUse"
                | "InvalidationBatchAlreadyExists"
                | "TooManyInvalidationsInProgress",
            ),
        )
        | (409 | 412, _) => Kind::Conflict,
        (_, Some("EntityNotFound" | "NoSuchInvalidation")) | (404, _) => Kind::NotFound,
        (401 | 403, _) => Kind::Denied,
        (500..=599, _) => Kind::Unavailable,
        (400 | 413, _) => Kind::Invalid,
        _ => Kind::Failed,
    };
    let detail = match (&code, message.is_empty()) {
        (Some(code), false) => format!("{code}: {message}"),
        (Some(code), true) => code.clone(),
        (None, _) => format!("HTTP {status}"),
    };
    CloudFrontError::new(
        kind,
        format!("CloudFront {op} failed (HTTP {status}): {detail}"),
    )
    .with_aws(code, request_id)
}

pub(super) fn missing(op: &str, what: &str) -> CloudFrontError {
    CloudFrontError::new(
        Kind::Failed,
        format!("CloudFront {op} response missing {what}"),
    )
}

pub(super) fn escape_path(segment: &str) -> String {
    percent_encoding::utf8_percent_encode(segment, percent_encoding::NON_ALPHANUMERIC)
        .to_string()
        .replace("%2D", "-")
        .replace("%2E", ".")
        .replace("%5F", "_")
}

pub(super) fn backoff(step: u32, base: Duration, cap: Duration) -> Duration {
    base.saturating_mul(1u32 << step.min(6)).min(cap)
}
