//! Livecell 运行期错误到 HTTP 响应 / AppErr 的映射；从 `livecell.rs` 拆出以控制单文件行数。
use super::http;
use axum::extract::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::{AppErr, Reject};
use kxed_livecell::{DocumentError, MountError, RuntimeError};

pub(super) fn runtime_error_response(error: RuntimeError) -> axum::response::Response {
    let status = runtime_status(&error);
    let mut body = serde_json::json!({ "error": public_runtime_message(&error) });
    // 404 同时代表 page 已回收与通知不存在：浏览器只凭稳定 code 停止重试并提示刷新。
    if matches!(error, RuntimeError::PageNotFound) {
        body["code"] = serde_json::Value::from(PAGE_GONE_CODE);
    }
    let mut response = (status, Json(body)).into_response();
    // 满载是暂时状态：带 Retry-After 的 503 让浏览器按退避重发，而不是当成终局失败。
    if matches!(error, RuntimeError::Busy { .. }) {
        response.headers_mut().insert(
            axum::http::header::RETRY_AFTER,
            axum::http::HeaderValue::from_static(crate::forward::RETRY_AFTER),
        );
    }
    response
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
    redact("livecell document render failed", error)
}

pub(super) fn mount_error_response(error: MountError) -> axum::response::Response {
    let status = mount_status(&error);
    http::json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": public_mount_message(&error) }))
            .expect("Livecell mount error JSON"),
    )
}

/// 组件、上传 handler 与序列化失败携带的是业务方的原始错误串，里面常见连接串、
/// 主机名与凭据；HTTP 出口只给固定文案，原文进本进程日志。
pub(crate) fn public_runtime_message(error: &RuntimeError) -> String {
    match error {
        RuntimeError::Component(detail) => redact("livecell component failed", detail),
        RuntimeError::Upload(detail) => redact("livecell upload handler failed", detail),
        RuntimeError::Serialization(detail) => {
            redact("livecell internal serialization error", detail)
        }
        RuntimeError::Navigation(MountError::Component(detail)) => {
            redact("livecell component failed", detail)
        }
        other => other.to_string(),
    }
}

pub(crate) fn public_mount_message(error: &MountError) -> String {
    match error {
        MountError::Component(detail) => redact("livecell component failed", detail),
        other => other.to_string(),
    }
}

fn redact(public: &str, detail: &impl std::fmt::Display) -> String {
    tracing::warn!(target: "kxed::livecell", detail = %detail, "{public}");
    public.to_string()
}

pub(super) fn mount_status(error: &MountError) -> StatusCode {
    match error {
        MountError::NotFound => StatusCode::NOT_FOUND,
        MountError::Capacity | MountError::Draining => StatusCode::SERVICE_UNAVAILABLE,
        MountError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        MountError::Component(_) => StatusCode::UNPROCESSABLE_ENTITY,
        MountError::Forbidden
        | MountError::PrivateTopicUnauthorized
        | MountError::SessionUnauthorized => StatusCode::FORBIDDEN,
        MountError::InvalidPath
        | MountError::DuplicatePath(_)
        | MountError::AmbiguousPath { .. }
        | MountError::TooManyTopics
        | MountError::Entropy
        | MountError::TokenCollision
        | MountError::SessionUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        // 归址不可用时宁可不创建 page：给可重试的 503 而不是 500。
        MountError::Addressing => StatusCode::SERVICE_UNAVAILABLE,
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
        RuntimeError::PageNotFound => StatusCode::NOT_FOUND,
        // navigate/remount 的目标路径被宿主授权层拒绝：与 HTTP router 上被拒的
        // 同一条路径给出同一个状态码。
        RuntimeError::Unauthorized | RuntimeError::Forbidden => StatusCode::FORBIDDEN,
        RuntimeError::NotificationNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Revision { .. } | RuntimeError::EventIdConflict => StatusCode::CONFLICT,
        // handler 已写完字节后 page 才被替换：可重试会重复上传副作用，独立成 409。
        RuntimeError::UploadRaced => StatusCode::CONFLICT,
        RuntimeError::InvalidNavigation
        | RuntimeError::InvalidNotification
        | RuntimeError::InvalidUpload
        | RuntimeError::InvalidMessage => StatusCode::BAD_REQUEST,
        RuntimeError::Navigation(MountError::NotFound) => StatusCode::NOT_FOUND,
        RuntimeError::Navigation(MountError::Forbidden) => StatusCode::FORBIDDEN,
        // 满载、drain 与归址不可用是本进程的暂时状态：给可重试的 503，浏览器的
        // POST 重试与重挂退避才不会把它记成一次结构性失败。
        RuntimeError::Navigation(
            MountError::Capacity | MountError::Draining | MountError::Addressing,
        ) => StatusCode::SERVICE_UNAVAILABLE,
        RuntimeError::Navigation(_) => StatusCode::UNPROCESSABLE_ENTITY,
        RuntimeError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        RuntimeError::ConnectRequired => StatusCode::BAD_REQUEST,
        RuntimeError::Entropy | RuntimeError::SessionNotFound | RuntimeError::TokenCollision => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        RuntimeError::UnsupportedKind | RuntimeError::Component(_) | RuntimeError::Upload(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        RuntimeError::UploadUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        RuntimeError::InvalidResponse(_) | RuntimeError::Serialization(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        RuntimeError::Addressing | RuntimeError::Busy { .. } => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) fn reject_app_error(error: Reject) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("Livecell connection rejected output: {error:?}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "postgres://user:hunter2@db.internal:5432";

    /// 两个出口（HTTP 响应与 WebSocket 侧的 `AppErr`）必须给出同一段固定文案。
    /// 只要有一条把业务原文交出去，脱敏就等于没做。
    #[test]
    fn every_public_exit_redacts_the_business_detail() {
        let error = RuntimeError::Component(SECRET.to_string());
        let public = public_runtime_message(&error);
        let app = runtime_app_error(RuntimeError::Component(SECRET.to_string()));
        let rendered = app.to_string();

        assert_eq!(public, "livecell component failed");
        assert_eq!(rendered, public);
        assert!(!rendered.contains(SECRET), "{rendered}");
        assert!(!rendered.contains("hunter2"), "{rendered}");
        assert_eq!(app.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[test]
    fn the_other_detail_carrying_variants_are_redacted_too() {
        for error in [
            RuntimeError::Upload(SECRET.to_string()),
            RuntimeError::Serialization(SECRET.to_string()),
            RuntimeError::Navigation(MountError::Component(SECRET.to_string())),
        ] {
            let rendered = runtime_app_error(error).to_string();
            assert!(!rendered.contains(SECRET), "{rendered}");
        }
        let mount = public_mount_message(&MountError::Component(SECRET.to_string()));
        assert!(!mount.contains(SECRET), "{mount}");
    }
}
