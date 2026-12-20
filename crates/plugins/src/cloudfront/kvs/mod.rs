//! CloudFront KeyValueStore 数据面客户端：按 KVS ARN 读写键，SigV4A 签名（服务 `cloudfront-keyvaluestore`，区域集 `*`）。

mod wire;

use super::api::{backoff, escape_path};
use super::error::{CloudFrontError, CloudFrontErrorKind as Kind};
use super::CloudFrontETag;
use crate::aws_sigv4::{AwsCredentials, AwsSigV4aSigner};
use kxed_runtime::http_client::{build_client, OutboundHttpOptions};
use reqwest::Method;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::time::Duration;
use wire::{
    account_of, classify, header, missing, parse_json, DeleteItem, DescribeBody, GetKeyBody,
    ListBody, PutItem, UpdateKeysBody,
};

const SERVICE: &str = "cloudfront-keyvaluestore";
const MAX_ATTEMPTS: u32 = 4;
const STALE_ETAG_MAX_RETRIES: u32 = 5;

/// KeyValueStore 当前状态；`etag` 是写键时 `If-Match` 要带的版本号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvsDescription {
    pub etag: CloudFrontETag,
    pub item_count: u64,
    pub total_size_in_bytes: u64,
    pub status: Option<String>,
}

/// 一页键值；`next_token` 为 `None` 表示已到最后一页。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvsPage {
    pub items: Vec<(String, String)>,
    pub next_token: Option<String>,
}

/// CloudFront KeyValueStore 客户端，凭据与 [`super::CloudFrontClient`] 相同。
pub struct CloudFrontKvsClient {
    signer: AwsSigV4aSigner,
    http: reqwest::Client,
    endpoint_override: Option<String>,
    retry_base: Duration,
}

struct Reply {
    etag: Option<String>,
    body: String,
}

impl CloudFrontKvsClient {
    pub fn new(credentials: AwsCredentials) -> Result<Self, CloudFrontError> {
        let signer = AwsSigV4aSigner::new(credentials, SERVICE, "*")?;
        let http =
            build_client(&OutboundHttpOptions::default().with_timeout(Duration::from_secs(30)))
                .map_err(|e| {
                    CloudFrontError::new(
                        Kind::Unavailable,
                        format!("KVS HTTP client init failed: {e}"),
                    )
                })?;
        Ok(Self {
            signer,
            http,
            endpoint_override: None,
            retry_base: Duration::from_millis(500),
        })
    }

    /// 改 API 地址；缺省按 ARN 里的账号号拼 `https://<账号>.cloudfront-kvs.global.api.aws`。
    #[must_use]
    pub fn with_endpoint(mut self, url: impl Into<String>) -> Self {
        self.endpoint_override = Some(url.into());
        self
    }

    /// 改重试退避起点，默认 500ms；本地替身测试可调小。
    #[must_use]
    pub fn with_retry_base(mut self, retry_base: Duration) -> Self {
        self.retry_base = retry_base;
        self
    }

    /// 读取当前 `ETag` 与键数量。
    pub async fn describe(&self, arn: &str) -> Result<KvsDescription, CloudFrontError> {
        let reply = self
            .call(
                arn,
                Method::GET,
                "",
                &[],
                None,
                None,
                "DescribeKeyValueStore",
            )
            .await?;
        let body: DescribeBody = parse_json("DescribeKeyValueStore", &reply.body)?;
        let etag = reply
            .etag
            .or(body.etag)
            .ok_or_else(|| missing("DescribeKeyValueStore", "ETag"))?;
        Ok(KvsDescription {
            etag: CloudFrontETag(etag),
            item_count: body.item_count,
            total_size_in_bytes: body.total_size_in_bytes,
            status: body.status,
        })
    }

    /// 读一个键；不存在时返回 `None`。
    pub async fn get_key(&self, arn: &str, key: &str) -> Result<Option<String>, CloudFrontError> {
        let path = format!("/keys/{}", escape_path(key));
        match self
            .call(arn, Method::GET, &path, &[], None, None, "GetKey")
            .await
        {
            Ok(reply) => Ok(Some(parse_json::<GetKeyBody>("GetKey", &reply.body)?.value)),
            Err(error) if error.kind() == Kind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// 列一页键值，`next_token` 传上一页返回的值。
    pub async fn list_keys(
        &self,
        arn: &str,
        next_token: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<KvsPage, CloudFrontError> {
        let max = max_results.map(|m| m.to_string());
        let mut query: Vec<(&str, &str)> = Vec::new();
        if let Some(token) = next_token {
            query.push(("NextToken", token));
        }
        if let Some(max) = &max {
            query.push(("MaxResults", max));
        }
        let reply = self
            .call(arn, Method::GET, "/keys", &query, None, None, "ListKeys")
            .await?;
        let body: ListBody = parse_json("ListKeys", &reply.body)?;
        Ok(KvsPage {
            items: body.items.into_iter().map(|i| (i.key, i.value)).collect(),
            next_token: body.next_token.filter(|t| !t.is_empty()),
        })
    }

    /// 写一个键，`if_match` 是 `describe` 或上次写入返回的 `ETag`；版本已被别人推进时返回 `is_stale_etag()` 为真的 `cloudfront_conflict`。
    pub async fn put_key(
        &self,
        arn: &str,
        key: &str,
        value: &str,
        if_match: &CloudFrontETag,
    ) -> Result<CloudFrontETag, CloudFrontError> {
        let path = format!("/keys/{}", escape_path(key));
        let body = serde_json::json!({ "Value": value }).to_string();
        let reply = self
            .call(
                arn,
                Method::PUT,
                &path,
                &[],
                Some(&if_match.0),
                Some(body),
                "PutKey",
            )
            .await?;
        reply
            .etag
            .map(CloudFrontETag)
            .ok_or_else(|| missing("PutKey", "ETag"))
    }

    /// 删一个键，`if_match` 同 [`Self::put_key`]。
    pub async fn delete_key(
        &self,
        arn: &str,
        key: &str,
        if_match: &CloudFrontETag,
    ) -> Result<CloudFrontETag, CloudFrontError> {
        let path = format!("/keys/{}", escape_path(key));
        let reply = self
            .call(
                arn,
                Method::DELETE,
                &path,
                &[],
                Some(&if_match.0),
                None,
                "DeleteKey",
            )
            .await?;
        reply
            .etag
            .map(CloudFrontETag)
            .ok_or_else(|| missing("DeleteKey", "ETag"))
    }

    /// 原子批量写入和删除键（`UpdateKeys`），`if_match` 同 [`Self::put_key`]；`puts` 与 `deletes` 均为空时直接返回 [`Self::describe`]。
    pub async fn update_keys(
        &self,
        arn: &str,
        puts: &[(&str, &str)],
        deletes: &[&str],
        if_match: &CloudFrontETag,
    ) -> Result<KvsDescription, CloudFrontError> {
        if puts.is_empty() && deletes.is_empty() {
            return self.describe(arn).await;
        }
        let payload = UpdateKeysBody {
            puts: puts
                .iter()
                .map(|&(key, value)| PutItem { key, value })
                .collect(),
            deletes: deletes.iter().map(|&key| DeleteItem { key }).collect(),
        };
        let body = serde_json::to_string(&payload).map_err(|e| {
            CloudFrontError::new(
                Kind::Invalid,
                format!("KVS UpdateKeys request encode failed: {e}"),
            )
        })?;
        let reply = self
            .call(
                arn,
                Method::POST,
                "/keys",
                &[],
                Some(&if_match.0),
                Some(body),
                "UpdateKeys",
            )
            .await?;
        let body: DescribeBody = parse_json("UpdateKeys", &reply.body)?;
        let etag = reply
            .etag
            .or(body.etag)
            .ok_or_else(|| missing("UpdateKeys", "ETag"))?;
        Ok(KvsDescription {
            etag: CloudFrontETag(etag),
            item_count: body.item_count,
            total_size_in_bytes: body.total_size_in_bytes,
            status: body.status,
        })
    }

    /// 取最新 `ETag` 后执行原子批量更新（`UpdateKeys`）；遇 `ETag` 过期时带短退避与抖动自动重读重试，最多重试 5 次。`puts` 与 `deletes` 均为空时直接返回 [`Self::describe`]。
    pub async fn update_keys_latest(
        &self,
        arn: &str,
        puts: &[(&str, &str)],
        deletes: &[&str],
    ) -> Result<KvsDescription, CloudFrontError> {
        if puts.is_empty() && deletes.is_empty() {
            return self.describe(arn).await;
        }
        for retry in 0..=STALE_ETAG_MAX_RETRIES {
            let etag = self.describe(arn).await?.etag;
            match self.update_keys(arn, puts, deletes, &etag).await {
                Err(error) if error.is_stale_etag() && retry < STALE_ETAG_MAX_RETRIES => {
                    tokio::time::sleep(stale_etag_delay(self.retry_base, retry)).await;
                }
                other => return other,
            }
        }
        unreachable!("stale ETag retry loop always returns on the final attempt")
    }

    /// 取最新 `ETag` 再写；被并发写抢先时重取一次再写。
    pub async fn put_key_latest(
        &self,
        arn: &str,
        key: &str,
        value: &str,
    ) -> Result<CloudFrontETag, CloudFrontError> {
        let etag = self.describe(arn).await?.etag;
        match self.put_key(arn, key, value, &etag).await {
            Err(error) if error.is_stale_etag() => {
                let etag = self.describe(arn).await?.etag;
                self.put_key(arn, key, value, &etag).await
            }
            other => other,
        }
    }

    /// 取最新 `ETag` 再删；被并发写抢先时重取一次再删，键已不存在时视为成功并返回当前 `ETag`。
    pub async fn delete_key_latest(
        &self,
        arn: &str,
        key: &str,
    ) -> Result<CloudFrontETag, CloudFrontError> {
        let etag = self.describe(arn).await?.etag;
        let result = match self.delete_key(arn, key, &etag).await {
            Err(error) if error.is_stale_etag() => {
                let etag = self.describe(arn).await?.etag;
                self.delete_key(arn, key, &etag).await
            }
            other => other,
        };
        match result {
            Err(error) if error.kind() == Kind::NotFound => Ok(self.describe(arn).await?.etag),
            other => other,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn call(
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

impl std::fmt::Debug for CloudFrontKvsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudFrontKvsClient")
            .field("endpoint_override", &self.endpoint_override)
            .finish_non_exhaustive()
    }
}

fn stale_etag_delay(retry_base: Duration, retry: u32) -> Duration {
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
