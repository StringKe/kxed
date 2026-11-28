use crate::http_client::{HttpClientError, HttpResponse};
use bytes::Bytes;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::StatusCode;
use serde::Serialize;

/// [`HttpFake`](crate::http_client::HttpFake) 路由给出的结局：一个回包，或一次连接失败、超时。
#[derive(Debug, Clone)]
pub struct FakeResponse {
    outcome: Outcome,
}

#[derive(Debug, Clone)]
enum Outcome {
    Reply {
        status: StatusCode,
        headers: HeaderMap,
        body: Bytes,
    },
    Connect,
    Timeout,
}

impl FakeResponse {
    /// 空回包；状态码不在 100 到 999 之间时 panic。
    #[track_caller]
    pub fn status(status: u16) -> Self {
        Self::reply(status_of(status), HeaderMap::new(), Bytes::new())
    }

    /// 200，`Content-Type: application/json`。
    #[track_caller]
    pub fn json<T: Serialize + ?Sized>(body: &T) -> Self {
        let body = serde_json::to_vec(body).unwrap_or_else(|error| {
            panic!("FakeResponse::json could not encode the body: {error}")
        });
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        Self::reply(StatusCode::OK, headers, body.into())
    }

    /// 200，`Content-Type: text/plain; charset=utf-8`。
    pub fn text(body: impl Into<String>) -> Self {
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        let body: String = body.into();
        Self::reply(StatusCode::OK, headers, Bytes::from(body))
    }

    /// 建连失败，请求没有发出：[`HttpClientError::Connect`]。
    pub fn connect_failure() -> Self {
        Self {
            outcome: Outcome::Connect,
        }
    }

    /// 发出后没有回音：[`HttpClientError::Timeout`]。
    pub fn timeout() -> Self {
        Self {
            outcome: Outcome::Timeout,
        }
    }

    /// 改写回包的状态码，例如 `FakeResponse::json(&body).with_status(422)`；对失败结局不起作用。
    #[track_caller]
    pub fn with_status(mut self, status: u16) -> Self {
        let code = status_of(status);
        if let Outcome::Reply { status, .. } = &mut self.outcome {
            *status = code;
        }
        self
    }

    /// 名字或值不合法时 panic；对失败结局不起作用。
    #[track_caller]
    pub fn header(mut self, name: &str, value: &str) -> Self {
        let name = HeaderName::try_from(name)
            .unwrap_or_else(|error| panic!("invalid header name {name:?}: {error}"));
        let value = HeaderValue::try_from(value)
            .unwrap_or_else(|error| panic!("invalid header value {value:?}: {error}"));
        if let Outcome::Reply { headers, .. } = &mut self.outcome {
            headers.append(name, value);
        }
        self
    }

    fn reply(status: StatusCode, headers: HeaderMap, body: Bytes) -> Self {
        Self {
            outcome: Outcome::Reply {
                status,
                headers,
                body,
            },
        }
    }

    pub(crate) fn into_outcome(self, target: &str) -> Result<HttpResponse, HttpClientError> {
        let target = target.to_owned();
        match self.outcome {
            Outcome::Reply {
                status,
                headers,
                body,
            } => Ok(HttpResponse::new(status, headers, body, &target)),
            Outcome::Connect => Err(HttpClientError::Connect { target }),
            Outcome::Timeout => Err(HttpClientError::Timeout { target }),
        }
    }
}

#[track_caller]
fn status_of(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or_else(|error| panic!("invalid status {status}: {error}"))
}
