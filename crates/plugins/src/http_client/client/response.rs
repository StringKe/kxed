use crate::http_client::HttpClientError;
use bytes::{Bytes, BytesMut};
use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 回包整读进内存的上限。更大的下载放到对象存储签名 URL 这类不经本进程的通道。
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
pub(super) struct BodyPolicy {
    pub(super) limit: Option<usize>,
    pub(super) skip_error_body: bool,
}

/// 已读完的回包。`send` 对任何状态码都返回它，`error_for_status` 再把 4xx 与 5xx 转成 [`HttpClientError::Status`]。
#[derive(Debug, Clone)]
pub struct HttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
    target: String,
}

impl HttpResponse {
    pub(crate) fn new(status: StatusCode, headers: HeaderMap, body: Bytes, target: &str) -> Self {
        Self {
            status,
            headers,
            body,
            target: target.to_owned(),
        }
    }

    /// 读入的字节先从进程预算 `budget` 取得，读完归还；声明了长度的回包一次取足，没声明的按到达的块逐块取。
    /// 预算在 `deadline` 前等不到是 `Timeout`，同时等预算的回包因此不会互相卡住超过这次尝试的期限。
    /// 只有 2xx 超过上限是 `TooLarge`（对方已执行完）；其余状态截到上限，结局仍按状态码分类。
    pub(super) async fn read(
        mut response: reqwest::Response,
        target: &str,
        budget: &Arc<Semaphore>,
        deadline: Instant,
        policy: BodyPolicy,
    ) -> Result<Self, HttpClientError> {
        let length = response.content_length().unwrap_or(0);
        let status = response.status();
        let headers = std::mem::take(response.headers_mut());
        let truncates = !status.is_success();
        if truncates && policy.skip_error_body {
            return Ok(Self::new(status, headers, Bytes::new(), target));
        }
        let limit = policy.limit.unwrap_or(MAX_RESPONSE_BYTES);
        if !truncates && length > limit as u64 {
            return policy.overflow(response, target).await;
        }
        let declared = usize::try_from(length).unwrap_or(limit).min(limit);
        let mut held = reserve(budget, declared, deadline, target).await?;
        // 声明的长度已确认不超过上限，按它一次分配，读大回包时不反复扩容。
        let mut body = BytesMut::with_capacity(declared);
        while let Some(mut chunk) = next_chunk(&mut response, target).await? {
            let room = limit - body.len();
            let full = chunk.len() > room;
            if full {
                if !truncates {
                    drop(held);
                    drop(body);
                    drop(chunk);
                    return policy.overflow(response, target).await;
                }
                chunk.truncate(room);
            }
            let beyond = (body.len() + chunk.len()).saturating_sub(held.num_permits());
            if beyond > 0 {
                held.merge(reserve(budget, beyond, deadline, target).await?);
            }
            body.extend_from_slice(&chunk);
            if full {
                break;
            }
        }
        Ok(Self::new(status, headers, body.freeze(), target))
    }

    #[cfg(feature = "testing")]
    pub(super) fn limit_fake(mut self, policy: BodyPolicy) -> Result<Self, HttpClientError> {
        if !self.is_success() && policy.skip_error_body {
            self.body = Bytes::new();
        } else if let Some(limit) = policy.limit {
            if self.is_success() && self.body.len() > limit {
                return Err(HttpClientError::TooLarge {
                    target: self.target,
                    limit,
                });
            }
            self.body.truncate(limit);
        }
        Ok(self)
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn is_success(&self) -> bool {
        self.status.is_success()
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// 不存在或不是可见 ASCII 时返回 `None`。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn bytes(&self) -> &Bytes {
        &self.body
    }

    /// 非 UTF-8 的字节按替换字符输出。
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// `Retry-After` 给出的等待时长，秒数与 HTTP 日期两种写法都认；没有或写错时为 `None`，日期已过时为零。
    pub fn retry_after(&self) -> Option<Duration> {
        parse_retry_after(self.header("retry-after")?)
    }

    /// 按 JSON 解析回包；结构不符返回 [`HttpClientError::Decode`]，转成 `AppErr` 是 502。
    /// 错误带回包状态码：非 2xx 回包解不开时按该状态分类，4xx 不算对方已执行。
    /// 原因只记错误类别与行列：serde_json 的原文会带上游字段值，可能是令牌或个人信息。
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, HttpClientError> {
        serde_json::from_slice(&self.body).map_err(|error| HttpClientError::Decode {
            target: self.target.clone(),
            status: self.status,
            reason: format!(
                "{:?} error at line {} column {}",
                error.classify(),
                error.line(),
                error.column()
            ),
        })
    }

    /// 4xx 与 5xx 转成 [`HttpClientError::Status`]，回包留在错误里；其他状态原样返回。
    pub fn error_for_status(self) -> Result<Self, HttpClientError> {
        if self.status.is_client_error() || self.status.is_server_error() {
            return Err(self.into_status_error());
        }
        Ok(self)
    }

    /// `receive_json` 与 `receive_text` 的判定：没有跟随的 3xx 也不是期望的回包。
    pub(crate) fn require_success(self) -> Result<Self, HttpClientError> {
        if self.status.is_success() {
            return Ok(self);
        }
        Err(self.into_status_error())
    }

    fn into_status_error(self) -> HttpClientError {
        HttpClientError::Status {
            target: self.target.clone(),
            response: Box::new(self),
        }
    }
}

impl BodyPolicy {
    async fn overflow(
        self,
        mut response: reqwest::Response,
        target: &str,
    ) -> Result<HttpResponse, HttpClientError> {
        // 指定请求上限时，只有读到正常结尾才能区分超限与断流。
        if self.limit.is_some() {
            while next_chunk(&mut response, target).await?.is_some() {}
        }
        Err(HttpClientError::TooLarge {
            target: target.to_owned(),
            limit: self.limit.unwrap_or(MAX_RESPONSE_BYTES),
        })
    }
}

async fn next_chunk(
    response: &mut reqwest::Response,
    target: &str,
) -> Result<Option<Bytes>, HttpClientError> {
    response.chunk().await.map_err(|error| {
        let target = target.to_owned();
        if error.is_timeout() {
            HttpClientError::Timeout { target }
        } else {
            HttpClientError::Transfer { target }
        }
    })
}

async fn reserve(
    budget: &Arc<Semaphore>,
    bytes: usize,
    deadline: Instant,
    target: &str,
) -> Result<OwnedSemaphorePermit, HttpClientError> {
    let timeout = || HttpClientError::Timeout {
        target: target.to_owned(),
    };
    let bytes = u32::try_from(bytes).map_err(|_| timeout())?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    tokio::time::timeout(remaining, budget.clone().acquire_many_owned(bytes))
        .await
        .map_err(|_| timeout())?
        .map_err(|_| timeout())
}

/// 解析 HTTP `Retry-After` 响应头值：支持非负秒数与 IMF-fixdate/RFC 850/asctime 日期；日期已过返回零，无法解析返回 `None`。
pub fn parse_retry_after(raw: &str) -> Option<Duration> {
    parse_retry_after_at(raw, SystemTime::now())
}

pub(crate) fn parse_retry_after_at(raw: &str, now: SystemTime) -> Option<Duration> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(now).unwrap_or_default())
}
