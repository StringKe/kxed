use super::{FieldViolation, ValidationMessages, VALIDATION_FAILED};
use crate::handler::AppErr;
use crate::RequestContext;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::{Extensions, HeaderMap, StatusCode};
use std::sync::Arc;

const VALIDATION_MESSAGE: &str = "request validation failed";

/// 422 `validation_failed`：每条 [`FieldViolation`] 的文案进 `fields`，整条进 `violations`；`Valid` 与 multipart 的类型拒绝共用。
pub(crate) fn validation_failed(violations: Vec<FieldViolation>) -> AppErr {
    violations.into_iter().fold(
        AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, VALIDATION_MESSAGE)
            .with_code(VALIDATION_FAILED),
        AppErr::with_violation,
    )
}

/// 应用装了 [`ValidationMessages`] 时，按本次请求的头改写文案；裸 axum 路由没有 `RequestContext`，保持英文。
#[derive(Debug)]
pub(crate) struct Localizer {
    messages: Arc<ValidationMessages>,
    headers: HeaderMap,
}

impl Localizer {
    pub(crate) fn of(extensions: &Extensions, headers: &HeaderMap) -> Option<Self> {
        let messages = extensions
            .get::<RequestContext>()?
            .state::<ValidationMessages>()?;
        Some(Self::new(messages, headers))
    }

    pub(crate) fn new(messages: Arc<ValidationMessages>, headers: &HeaderMap) -> Self {
        Self {
            messages,
            headers: negotiation_headers(headers),
        }
    }

    pub(crate) fn rewrite(&self, violations: &mut [FieldViolation]) {
        self.messages.rewrite(&self.headers, violations);
    }
}

/// 请求体解析会消费整条请求；只留语言协商要读的两个头，校验通过的请求不必复制整份 HeaderMap。
fn negotiation_headers(headers: &HeaderMap) -> HeaderMap {
    let mut kept = HeaderMap::new();
    for name in [ACCEPT_LANGUAGE, COOKIE] {
        for value in headers.get_all(&name) {
            kept.append(name.clone(), value.clone());
        }
    }
    kept
}
