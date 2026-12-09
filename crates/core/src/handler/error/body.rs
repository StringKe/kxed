//! 所有传输共用的错误载荷：HTTP 响应体、SSE 与 Tauri 的 `error` 帧、WS、TCP、UDP 回帧与 OpenAPI schema 都是这一个结构。

use super::{is_code, AppErr, Failure, FailureClass, FieldErrors, UNCODED};
use crate::handler::FieldViolation;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// `AppErr` 的线上形状，[`AppErr::body`] 与 [`AppErr::from_error_body`] 往返无损。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = AppErr)]
pub struct ErrorBody {
    /// 机器码，没有设置时是 `app_error`。
    pub error: String,
    pub message: String,
    /// HTTP 状态语义，非 HTTP 传输也带，客户端据此分类。
    pub status: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schema(inline)]
    pub violations: Vec<ViolationBody>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(inline)]
    pub failure: Option<FailureBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ViolationBody {
    pub field: String,
    pub rule: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    pub message: String,
}

/// 重发语义：`class` 是失败分类，`executed` 表示函数体可能已经执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FailureBody {
    #[schema(inline)]
    pub class: FailureClass,
    pub executed: bool,
}

impl AppErr {
    /// 线上载荷；`fields` 按字段聚合，`violations` 保留规则与参数。
    pub fn body(&self) -> ErrorBody {
        let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, message) in self.field_errors() {
            fields
                .entry(field.clone())
                .or_default()
                .push(message.clone());
        }
        let violations = self
            .violations()
            .iter()
            .map(|violation| ViolationBody {
                field: violation.field().to_owned(),
                rule: violation.rule().to_owned(),
                params: violation
                    .params()
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .collect(),
                message: violation.message().to_owned(),
            })
            .collect();
        ErrorBody {
            error: self.code().unwrap_or(UNCODED).to_owned(),
            message: self.message.clone(),
            status: self.status.as_u16(),
            fields,
            violations,
            details: self
                .details()
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
            retry_after: self.retry_after_secs,
            failure: self.failure.map(|failure| FailureBody {
                class: failure.class,
                executed: failure.executed,
            }),
            request_id: None,
        }
    }

    /// 从线上载荷还原。不合规的 code 与和状态码矛盾的分类丢弃，其余原样保留。
    pub fn from_error_body(body: ErrorBody) -> Self {
        let status = StatusCode::from_u16(body.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut error = AppErr::new(status, body.message);
        if body.error != UNCODED && is_code(&body.error) {
            error.code = Some(Cow::Owned(body.error));
        }
        error.retry_after_secs = body.retry_after;
        error.details = body
            .details
            .into_iter()
            .map(|(key, value)| (Cow::Owned(key), value))
            .collect();
        let failure = body.failure.map(|failure| Failure {
            class: failure.class,
            executed: failure.executed,
        });
        error.failure = failure.filter(|failure| failure.fits(status));
        let mut errors = FieldErrors::default();
        let mut covered: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for violation in body.violations {
            covered
                .entry(violation.field.clone())
                .or_default()
                .push(violation.message.clone());
            errors
                .fields
                .push((violation.field.clone(), violation.message.clone()));
            errors.violations.push(FieldViolation::decoded(
                violation.field,
                violation.rule,
                violation.params.into_iter().collect(),
                violation.message,
            ));
        }
        for (field, messages) in body.fields {
            let mut seen = covered.remove(&field).unwrap_or_default();
            for message in messages {
                if let Some(at) = seen.iter().position(|existing| *existing == message) {
                    seen.remove(at);
                } else {
                    errors.fields.push((field.clone(), message));
                }
            }
        }
        if !errors.fields.is_empty() {
            error.fields = Some(Box::new(errors));
        }
        error
    }

    /// 从另一个进程或网关回来的 JSON 还原；体不是 [`ErrorBody`] 时按 `status` 与体内的 `message` 造一个没有 code 的错误。
    pub fn from_body(status: StatusCode, body: &serde_json::Value) -> Self {
        match serde_json::from_value::<ErrorBody>(body.clone()) {
            Ok(decoded) => Self::from_error_body(decoded),
            Err(_) => {
                let message = body
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_else(|| status.canonical_reason().unwrap_or("error"));
                AppErr::new(status, message)
            }
        }
    }
}
