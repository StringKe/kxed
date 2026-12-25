//! 所有传输共用的错误载荷：HTTP 响应体、SSE 与 Tauri 的 `error` 帧、WS、TCP、UDP 回帧与 OpenAPI schema 都是这一个结构。

use super::{AppErr, Failure, FailureClass, FieldErrors, UNCODED, is_code};
use crate::handler::FieldViolation;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use utoipa::ToSchema;

/// `AppErr` 的线上形状。每个字段内的消息和 `violations` 各自保序，跨字段的添加顺序不编码。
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

    /// 从线上载荷还原。忽略请求级 `request_id`、不合规的 code 与和状态码矛盾的分类。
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
        let fields = merge_fields(body.fields, &body.violations);
        if !fields.is_empty() {
            let violations = body
                .violations
                .into_iter()
                .map(|v| {
                    FieldViolation::decoded(
                        v.field,
                        v.rule,
                        v.params.into_iter().collect(),
                        v.message,
                    )
                })
                .collect();
            error.fields = Some(Box::new(FieldErrors { fields, violations }));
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

fn merge_fields(
    mut fields: BTreeMap<String, Vec<String>>,
    violations: &[ViolationBody],
) -> Vec<(String, String)> {
    let mut result = Vec::with_capacity(violations.len());
    for messages in fields.values_mut() {
        messages.reverse();
    }
    let mut covered = HashMap::<&str, HashMap<String, usize>>::new();
    'rules: for v in violations {
        if let Some(count) = covered
            .get_mut(v.field.as_str())
            .and_then(|seen| seen.get_mut(&v.message))
        {
            if *count > 0 {
                *count -= 1;
                continue;
            }
        }
        if let Some(messages) = fields.get_mut(&v.field) {
            while let Some(message) = messages.pop() {
                if message == v.message {
                    result.push((v.field.clone(), message));
                    continue 'rules;
                }
                *covered
                    .entry(&v.field)
                    .or_default()
                    .entry(message.clone())
                    .or_default() += 1;
                result.push((v.field.clone(), message));
            }
        }
        result.push((v.field.clone(), v.message.clone()));
    }
    for (field, messages) in fields {
        result.extend(messages.into_iter().rev().map(|m| (field.clone(), m)));
    }
    result
}
