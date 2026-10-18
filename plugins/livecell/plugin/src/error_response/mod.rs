//! Livecell 运行期错误到 HTTP 响应 / AppErr 的映射；从 `livecell.rs` 拆出以控制单文件行数。
use super::http;
use axum::extract::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::{AppErr, Reject};
use kxed_livecell::{DocumentError, LiveError, LiveErrorKind, MountError, RuntimeError};

mod failure;
mod page;
mod result;

pub use failure::runtime_error_of;
pub(crate) use page::{Exits, FirstScreen};

pub(super) fn runtime_error_response(error: RuntimeError) -> axum::response::Response {
    let status = runtime_status(&error);
    let mut body = serde_json::json!({ "error": public_runtime_message(&error) });
    // 404 同时代表 page 已回收与通知不存在：浏览器只凭稳定 code 停止重试并提示刷新。
    if matches!(error, RuntimeError::PageNotFound) {
        body["code"] = serde_json::Value::from(PAGE_GONE_CODE);
    }
    if let Some(live) = runtime_live_error(&error) {
        describe_live_error(&mut body, live);
    }
    let mut response = (status, Json(body)).into_response();
    if runtime_retryable(&error) {
        retry_after_header(&mut response);
    }
    response
}

/// 组件错误在 HTTP 响应体里同样带稳定 code 与字段，浏览器与 Fly 据此区分拒绝、缺失与暂时故障。
pub(crate) fn describe_live_error(body: &mut serde_json::Value, error: &LiveError) {
    body["code"] = serde_json::Value::from(error.code());
    if let Some(field) = error.field() {
        body["field"] = serde_json::Value::from(field);
    }
}

pub(crate) fn runtime_live_error(error: &RuntimeError) -> Option<&LiveError> {
    match error {
        RuntimeError::Component(live)
        | RuntimeError::Upload(live)
        | RuntimeError::Navigation(MountError::Component(live)) => Some(live),
        _ => None,
    }
}

/// 满载、drain、归址不可用与后端暂不可用都是暂时状态：带 Retry-After 的 503 让浏览器按退避重发，
/// 而不是当成终局失败。`UploadUnavailable` 是部署缺 handler，重试不会好转。
fn runtime_retryable(error: &RuntimeError) -> bool {
    match error {
        RuntimeError::Busy { .. } | RuntimeError::Addressing => true,
        RuntimeError::Navigation(mount) => mount_retryable(mount),
        RuntimeError::Component(live) | RuntimeError::Upload(live) => live.kind().is_retryable(),
        _ => false,
    }
}

fn mount_retryable(error: &MountError) -> bool {
    match error {
        MountError::Capacity
        | MountError::Draining
        | MountError::Addressing
        | MountError::Timeout => true,
        MountError::Component(live) => live.kind().is_retryable(),
        _ => false,
    }
}

fn retry_after_header(response: &mut axum::response::Response) {
    response.headers_mut().insert(
        axum::http::header::RETRY_AFTER,
        axum::http::HeaderValue::from_static(crate::forward::RETRY_AFTER),
    );
}

pub(crate) const PAGE_GONE_CODE: &str = "page_gone";

pub(super) fn document_error_response(error: &DocumentError) -> axum::response::Response {
    let message = public_document_message(error);
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": message })),
    )
        .into_response()
}

/// 本地首屏与 owner 侧转发首屏共用：浏览器文案同形，原因都进渲染所在进程的日志。
pub(crate) fn public_document_message(error: &DocumentError) -> String {
    public_document_message_in(redaction_window(), error)
}

pub(crate) fn public_document_message_in(
    warnings: &kxed_livecell::WarnWindow,
    error: &DocumentError,
) -> String {
    redact_in(warnings, "livecell document render failed", error)
}

pub(super) fn mount_error_response(error: MountError) -> axum::response::Response {
    let status = mount_status(&error);
    let mut body = serde_json::json!({ "error": public_mount_message(&error) });
    if let MountError::Component(live) = &error {
        describe_live_error(&mut body, live);
    }
    let mut response = http::json_bytes(
        status,
        serde_json::to_vec(&body).expect("Livecell mount error JSON"),
    );
    if mount_retryable(&error) {
        retry_after_header(&mut response);
    }
    response
}

/// 上传 handler 与序列化失败、组件的依赖故障与内部错误携带的是业务方的原始错误串，
/// 里面常见连接串、主机名与凭据；HTTP 出口只给固定文案，原文进本进程日志。
pub(crate) fn public_runtime_message(error: &RuntimeError) -> String {
    public_runtime_message_in(redaction_window(), error)
}

pub(crate) fn public_runtime_message_in(
    warnings: &kxed_livecell::WarnWindow,
    error: &RuntimeError,
) -> String {
    if let Some(live) = runtime_live_error(error) {
        return public_live_message_in(warnings, live);
    }
    match error {
        RuntimeError::Serialization(detail) => {
            redact_in(warnings, "livecell internal serialization error", detail)
        }
        other => other.to_string(),
    }
}

pub(crate) fn public_mount_message(error: &MountError) -> String {
    public_mount_message_in(redaction_window(), error)
}

pub(crate) fn public_mount_message_in(
    warnings: &kxed_livecell::WarnWindow,
    error: &MountError,
) -> String {
    match error {
        MountError::Component(live) => public_live_message_in(warnings, live),
        other => other.to_string(),
    }
}

/// 用户可见类别是业务结论，只记低级别日志；依赖故障与内部错误按进程级窗口合并，原文只进日志。
fn public_live_message_in(warnings: &kxed_livecell::WarnWindow, error: &LiveError) -> String {
    let code = error.code();
    match error.kind() {
        LiveErrorKind::Conflict => {
            tracing::info!(target: "kxed::livecell", code, "{}", error.message())
        }
        LiveErrorKind::Unconfirmed => {
            tracing::warn!(target: "kxed::livecell", code, "{}", error.message())
        }
        LiveErrorKind::Unavailable => {
            if let Some(suppressed) = warnings.admit() {
                tracing::warn!(target: "kxed::livecell", code, error = %error, suppressed, "{}", error.message());
            }
        }
        kind if kind.is_public() => {
            tracing::debug!(target: "kxed::livecell", code, "{}", error.message())
        }
        _ => {
            if let Some(suppressed) = warnings.admit() {
                tracing::error!(target: "kxed::livecell", code, error = %error, suppressed, "{}", error.message());
            }
        }
    }
    error.message().to_string()
}

/// 业务错误按请求速率出现，原文进日志但按进程级窗口合并，逐次的失败由各出口的计数承担。
pub(crate) fn redaction_window() -> &'static kxed_livecell::WarnWindow {
    static WARNINGS: std::sync::LazyLock<kxed_livecell::WarnWindow> =
        std::sync::LazyLock::new(Default::default);
    &WARNINGS
}

fn redact_in(
    warnings: &kxed_livecell::WarnWindow,
    public: &str,
    detail: &impl std::fmt::Display,
) -> String {
    if let Some(suppressed) = warnings.admit() {
        tracing::warn!(target: "kxed::livecell", error = %detail, suppressed, "{public}");
    }
    public.to_string()
}

/// 组件错误按 kind 定状态码；未知 kind 按内部错误回 500，不当成用户可修正的输入错误。
pub(crate) fn live_status(error: &LiveError) -> StatusCode {
    match error.kind() {
        LiveErrorKind::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        LiveErrorKind::Forbidden => StatusCode::FORBIDDEN,
        LiveErrorKind::NotFound => StatusCode::NOT_FOUND,
        LiveErrorKind::Conflict | LiveErrorKind::Unconfirmed => StatusCode::CONFLICT,
        LiveErrorKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(super) fn mount_status(error: &MountError) -> StatusCode {
    match error {
        MountError::NotFound => StatusCode::NOT_FOUND,
        MountError::Capacity | MountError::Draining | MountError::Timeout => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        MountError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        MountError::Component(live) => live_status(live),
        MountError::PrivateTopicUnauthorized | MountError::SessionUnauthorized => {
            StatusCode::FORBIDDEN
        }
        MountError::InvalidPath
        | MountError::DuplicatePath(_)
        | MountError::AmbiguousPath { .. }
        | MountError::TooManyTopics
        | MountError::Entropy
        | MountError::TokenCollision
        | MountError::SessionUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        // 归址不可用时宁可不创建 page：给可重试的 503 而不是 500。
        MountError::Addressing => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `AppErr` 的 message 会被 `IntoResponse` 原样写进响应体，所以这里必须走与
/// `runtime_error_response` 同一条脱敏：同一个错误不能因为走的是 WebSocket
/// 入口就把业务原始错误串（常见连接串、主机名与凭据）交给对端。
pub(super) fn runtime_app_error(error: RuntimeError) -> AppErr {
    AppErr::new(runtime_status(&error), public_runtime_message(&error))
}

pub(super) fn runtime_status(error: &RuntimeError) -> StatusCode {
    match error {
        // 会话判为不存在或已过期时确知没有执行，与 page、通知不存在同为 404。
        RuntimeError::PageNotFound | RuntimeError::SessionNotFound => StatusCode::NOT_FOUND,
        // navigate/remount 的目标路径被宿主授权层拒绝：与 HTTP router 上被拒的
        // 同一条路径给出同一个状态码。
        RuntimeError::Unauthorized | RuntimeError::Forbidden => StatusCode::FORBIDDEN,
        RuntimeError::NotificationNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Revision { .. } | RuntimeError::EventIdConflict => StatusCode::CONFLICT,
        // handler 已写完字节后 page 才被替换：可重试会重复上传副作用，独立成 409。
        // 被停机中止的命令与等不到 owner 回执的跨节点调用同理：409 让调用方对齐状态，而不是重发。
        RuntimeError::UploadRaced | RuntimeError::Interrupted | RuntimeError::OutcomeUnknown => {
            StatusCode::CONFLICT
        }
        RuntimeError::InvalidNavigation
        | RuntimeError::InvalidNotification
        | RuntimeError::InvalidUpload
        | RuntimeError::InvalidMessage => StatusCode::BAD_REQUEST,
        RuntimeError::Component(live) | RuntimeError::Upload(live) => live_status(live),
        RuntimeError::Navigation(MountError::NotFound) => StatusCode::NOT_FOUND,
        RuntimeError::Navigation(MountError::Component(live)) => live_status(live),
        // 满载、drain 与归址不可用是本进程的暂时状态：给可重试的 503，浏览器的
        // POST 重试与重挂退避才不会把它记成一次结构性失败。
        RuntimeError::Navigation(
            MountError::Capacity
            | MountError::Draining
            | MountError::Addressing
            | MountError::Timeout,
        ) => StatusCode::SERVICE_UNAVAILABLE,
        RuntimeError::Navigation(_) => StatusCode::UNPROCESSABLE_ENTITY,
        RuntimeError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        RuntimeError::ConnectRequired => StatusCode::BAD_REQUEST,
        RuntimeError::UnsupportedKind => StatusCode::UNPROCESSABLE_ENTITY,
        RuntimeError::Addressing | RuntimeError::Busy { .. } => StatusCode::SERVICE_UNAVAILABLE,
        // `UploadUnavailable` 是部署缺 handler，重试不会好转，不给 503；engine 新增的变体先按内部错误。
        RuntimeError::Entropy
        | RuntimeError::TokenCollision
        | RuntimeError::UploadUnavailable
        | RuntimeError::InvalidResponse(_)
        | RuntimeError::Serialization(_) => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(super) fn reject_app_error(error: Reject) -> AppErr {
    AppErr::from(error)
}

#[cfg(test)]
mod tests;
