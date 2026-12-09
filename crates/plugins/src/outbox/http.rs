//! 统一出站 HTTP Webhook 投递器（供 `notify::HttpChannel` 与 `webhook::HttpWebhookTransport` 共享）。

use crate::http_client::{HttpClient, HttpClientError};

/// 判断 HTTP 状态码是否可退避重试：408、429 与 5xx 可重试，其余 3xx/4xx 为永久失败。
pub fn is_retryable_http_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

/// 统一出站 HTTP 投递错误分类。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpDeliveryError {
    pub status: Option<u16>,
    pub retryable: bool,
    pub message: String,
}

/// 统一处理 `HttpClient::receive_text` 的返回语义：
/// 2xx 与超过响应体上限的 2xx（`TooLarge`）均判为送达，避免重放换幂等键导致重复投递。
pub fn interpret_delivery_result(
    result: Result<String, HttpClientError>,
) -> Result<(), HttpClientError> {
    match result {
        Ok(_) | Err(HttpClientError::TooLarge { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}

/// 将 `HttpClientError` 分类为可重试或永久失败的出站 HTTP 投递错误。
pub fn classify_delivery_error(error: HttpClientError) -> HttpDeliveryError {
    match error {
        HttpClientError::Status { response, .. } => {
            let status = response.status().as_u16();
            HttpDeliveryError {
                status: Some(status),
                retryable: is_retryable_http_status(status),
                message: format!("upstream returned HTTP {status}"),
            }
        }
        error @ (HttpClientError::InvalidRequest { .. }
        | HttpClientError::PrivateTarget { .. }
        | HttpClientError::PrivateUpstream { .. }) => HttpDeliveryError {
            status: None,
            retryable: false,
            message: error.to_string(),
        },
        error => HttpDeliveryError {
            status: None,
            retryable: true,
            message: error.to_string(),
        },
    }
}

/// 使用 `HttpClient` 发送原始字节体的 POST Webhook 请求，复用统一的送达判定与重试分类。
pub async fn post_webhook_bytes<'a, I>(
    client: &HttpClient,
    url: &str,
    headers: I,
    body: Vec<u8>,
) -> Result<u16, HttpDeliveryError>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut req = client.post(url);
    for (name, value) in headers {
        req = req.header(name, value);
    }
    match interpret_delivery_result(req.body(body).receive_text().await) {
        Ok(()) => Ok(200),
        Err(error) => Err(classify_delivery_error(error)),
    }
}

/// 使用 `HttpClient` 发送 JSON 体的 POST Webhook 请求，保留原始 `HttpClientError` 供调用方策略分流。
pub async fn post_webhook_json_raw<T: serde::Serialize + ?Sized>(
    client: &HttpClient,
    url: &str,
    idempotency_key: &str,
    json_body: &T,
) -> Result<(), HttpClientError> {
    let sent = client
        .post(url)
        .header("idempotency-key", idempotency_key)
        .json(json_body)
        .receive_text()
        .await;
    interpret_delivery_result(sent)
}

#[cfg(test)]
mod tests {
    use super::{classify_delivery_error, interpret_delivery_result, is_retryable_http_status};
    use crate::http_client::HttpClientError;

    #[test]
    fn retryable_status_classification_matches_contract() {
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(is_retryable_http_status(status), "{status}");
        }
        for status in [200, 301, 302, 400, 401, 403, 404, 422] {
            assert!(!is_retryable_http_status(status), "{status}");
        }
    }

    #[test]
    fn too_large_response_counts_as_delivered() {
        let result = Err(HttpClientError::TooLarge {
            target: "POST https://example.com".to_owned(),
            limit: 1024,
        });
        assert!(interpret_delivery_result(result).is_ok());
    }

    #[test]
    fn invalid_request_is_permanent_failure() {
        let classified = classify_delivery_error(HttpClientError::InvalidRequest {
            target: "POST".to_owned(),
            reason: "bad url".to_owned(),
        });
        assert!(!classified.retryable);
        assert_eq!(classified.status, None);
    }

    #[test]
    fn private_target_and_private_upstream_are_permanent_failures() {
        for err in [
            HttpClientError::PrivateTarget {
                target: "POST http://169.254.169.254/latest/meta-data/".to_owned(),
            },
            HttpClientError::PrivateUpstream {
                target: "POST http://127.0.0.1:8080/hook".to_owned(),
            },
        ] {
            let classified = classify_delivery_error(err);
            assert!(
                !classified.retryable,
                "private address block must not be retried: {classified:?}"
            );
            assert_eq!(classified.status, None);
        }
    }
}
