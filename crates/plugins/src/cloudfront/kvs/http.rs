use super::CloudFrontKvsClient;
use super::wire::{account_of, classify, header};
use crate::cloudfront::api::{backoff, escape_path};
use crate::cloudfront::error::{CloudFrontError, CloudFrontErrorKind as Kind};
use reqwest::Method;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::time::Duration;

const MAX_ATTEMPTS: u32 = 4;

pub(super) struct Reply {
    pub(super) etag: Option<String>,
    pub(super) body: String,
}

impl CloudFrontKvsClient {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn call(
        &self,
        arn: &str,
        method: Method,
        suffix: &str,
        query: &[(&str, &str)],
        if_match: Option<&str>,
        body: Option<String>,
        op: &str,
    ) -> Result<Reply, CloudFrontError> {
        let base = match &self.endpoint_override {
            Some(url) => url.trim_end_matches('/').to_owned(),
            None => format!("https://{}.cloudfront-kvs.global.api.aws", account_of(arn)?),
        };
        let mut url = url::Url::parse(&format!(
            "{base}/key-value-stores/{}{suffix}",
            escape_path(arn)
        ))
        .map_err(|e| CloudFrontError::new(Kind::Invalid, format!("invalid KVS URL: {e}")))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self
                .send(&method, url.as_str(), if_match, body.clone(), op)
                .await
            {
                Err(error) if attempt < MAX_ATTEMPTS && error.is_retryable() => {
                    tokio::time::sleep(backoff(attempt - 1, self.retry_base, self.retry_base * 8))
                        .await;
                }
                other => return other,
            }
        }
    }

    async fn send(
        &self,
        method: &Method,
        url: &str,
        if_match: Option<&str>,
        body: Option<String>,
        op: &str,
    ) -> Result<Reply, CloudFrontError> {
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if body.is_some() {
            headers.push(("content-type", "application/json"));
        }
        if let Some(etag) = if_match {
            headers.push(("if-match", etag));
        }
        let response = self
            .signer
            .request(
                &self.http,
                method.clone(),
                url,
                &headers,
                body.map(String::into_bytes).unwrap_or_default(),
            )?
            .send()
            .await
            .map_err(|e| {
                CloudFrontError::new(Kind::Unavailable, format!("KVS {op} request failed: {e}"))
            })?;
        let status = response.status().as_u16();
        let etag = header(&response, "etag");
        let error_type = header(&response, "x-amzn-errortype");
        let request_id = header(&response, "x-amzn-requestid");
        let body = response.text().await.map_err(|e| {
            CloudFrontError::new(Kind::Unavailable, format!("KVS {op} body read failed: {e}"))
        })?;
        if (200..300).contains(&status) {
            return Ok(Reply { etag, body });
        }
        Err(classify(op, status, error_type, request_id, &body))
    }
}

pub(super) fn stale_etag_delay(retry_base: Duration, retry: u32) -> Duration {
    if retry_base.is_zero() {
        return Duration::ZERO;
    }
    let base = (retry_base / 10).max(Duration::from_millis(1));
    let cap = base.saturating_mul(10).min(Duration::from_millis(500));
    let exp = backoff(retry, base, cap);
    let jitter_bound_ms = base.as_millis().clamp(1, 50) as u64;
    let jitter_ms = RandomState::new().hash_one(retry) % jitter_bound_ms;
    exp.saturating_add(Duration::from_millis(jitter_ms))
}
