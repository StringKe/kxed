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
    if runtime_retryable(&error) {
        retry_after_header(&mut response);
    }
    response
}

/// 满载、drain、归址不可用与后端暂不可用都是暂时状态：带 Retry-After 的 503 让浏览器按退避重发，
/// 而不是当成终局失败。`UploadUnavailable` 是部署缺 handler，重试不会好转。
fn runtime_retryable(error: &RuntimeError) -> bool {
    match error {
        RuntimeError::Busy { .. } | RuntimeError::Addressing => true,
        RuntimeError::Navigation(mount) => mount_retryable(mount),
        _ => false,
    }
}

fn mount_retryable(error: &MountError) -> bool {
    matches!(
        error,
        MountError::Capacity
            | MountError::Draining
            | MountError::Addressing
            | MountError::Timeout
            | MountError::Unavailable(_)
    )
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
    let mut response = http::json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": public_mount_message(&error) }))
            .expect("Livecell mount error JSON"),
    );
    if mount_retryable(&error) {
        retry_after_header(&mut response);
    }
    response
}

/// 组件、上传 handler 与序列化失败携带的是业务方的原始错误串，里面常见连接串、
/// 主机名与凭据；HTTP 出口只给固定文案，原文进本进程日志。
pub(crate) fn public_runtime_message(error: &RuntimeError) -> String {
    public_runtime_message_in(redaction_window(), error)
}

pub(crate) fn public_runtime_message_in(
    warnings: &kxed_livecell::WarnWindow,
    error: &RuntimeError,
) -> String {
    match error {
        RuntimeError::Component(detail) => redact_in(warnings, "livecell component failed", detail),
        RuntimeError::Upload(detail) => {
            redact_in(warnings, "livecell upload handler failed", detail)
        }
        RuntimeError::Serialization(detail) => {
            redact_in(warnings, "livecell internal serialization error", detail)
        }
        RuntimeError::Navigation(
            mount @ (MountError::Component(_) | MountError::Unavailable(_)),
        ) => public_mount_message_in(warnings, mount),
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
        MountError::Component(detail) => redact_in(warnings, "livecell component failed", detail),
        MountError::Unavailable(detail) => {
            redact_in(warnings, "livecell page dependency unavailable", detail)
        }
        other => other.to_string(),
    }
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
        tracing::warn!(target: "kxed::livecell", detail = %detail, suppressed, "{public}");
    }
    public.to_string()
}

pub(super) fn mount_status(error: &MountError) -> StatusCode {
    match error {
        MountError::NotFound => StatusCode::NOT_FOUND,
        MountError::Capacity
        | MountError::Draining
        | MountError::Timeout
        | MountError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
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
        // 被停机中止的命令与等不到 owner 回执的跨节点调用同理：409 让调用方对齐状态，而不是重发。
        RuntimeError::UploadRaced | RuntimeError::Interrupted | RuntimeError::OutcomeUnknown => {
            StatusCode::CONFLICT
        }
        RuntimeError::InvalidNavigation
        | RuntimeError::InvalidNotification
        | RuntimeError::InvalidUpload
        | RuntimeError::InvalidMessage => StatusCode::BAD_REQUEST,
        RuntimeError::Navigation(MountError::NotFound) => StatusCode::NOT_FOUND,
        RuntimeError::Navigation(MountError::Forbidden) => StatusCode::FORBIDDEN,
        // 满载、drain 与归址不可用是本进程的暂时状态：给可重试的 503，浏览器的
        // POST 重试与重挂退避才不会把它记成一次结构性失败。
        RuntimeError::Navigation(
            MountError::Capacity
            | MountError::Draining
            | MountError::Addressing
            | MountError::Timeout
            | MountError::Unavailable(_),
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
    fn every_transient_unavailable_carries_retry_after() {
        use axum::http::header::RETRY_AFTER;
        let runtime = [
            RuntimeError::Busy { resource: "queue" },
            RuntimeError::Addressing,
            RuntimeError::Navigation(MountError::Capacity),
            RuntimeError::Navigation(MountError::Draining),
            RuntimeError::Navigation(MountError::Addressing),
            RuntimeError::Navigation(MountError::Timeout),
            RuntimeError::Navigation(MountError::Unavailable(SECRET.to_string())),
        ];
        for error in runtime {
            let label = format!("{error:?}");
            let response = runtime_error_response(error);
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{label}"
            );
            assert!(response.headers().contains_key(RETRY_AFTER), "{label}");
        }
        for error in [
            MountError::Capacity,
            MountError::Draining,
            MountError::Addressing,
            MountError::Timeout,
            MountError::Unavailable(SECRET.to_string()),
        ] {
            let label = format!("{error:?}");
            let response = mount_error_response(error);
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{label}"
            );
            assert!(response.headers().contains_key(RETRY_AFTER), "{label}");
        }
        let missing_handler = runtime_error_response(RuntimeError::UploadUnavailable);
        assert!(!missing_handler.headers().contains_key(RETRY_AFTER));
    }

    #[test]
    fn an_interrupted_command_asks_for_a_resync_instead_of_a_resend() {
        for error in [RuntimeError::Interrupted, RuntimeError::OutcomeUnknown] {
            let label = format!("{error:?}");
            let response = runtime_error_response(error);
            assert_eq!(response.status(), StatusCode::CONFLICT, "{label}");
            assert!(
                !response
                    .headers()
                    .contains_key(axum::http::header::RETRY_AFTER),
                "{label}"
            );
        }
    }

    #[test]
    fn redaction_warnings_are_merged_into_one_per_window() {
        let warnings = crate::warn_count::WarnCount::default();
        let window = kxed_livecell::WarnWindow::default();
        let guard = tracing::subscriber::set_default(warnings.clone());
        for _ in 0..50 {
            assert_eq!(
                redact_in(&window, "livecell component failed", &SECRET),
                "livecell component failed"
            );
        }
        drop(guard);
        assert_eq!(warnings.count(), 1);
    }

    #[test]
    fn the_other_detail_carrying_variants_are_redacted_too() {
        for error in [
            RuntimeError::Upload(SECRET.to_string()),
            RuntimeError::Serialization(SECRET.to_string()),
            RuntimeError::Navigation(MountError::Component(SECRET.to_string())),
            RuntimeError::Navigation(MountError::Unavailable(SECRET.to_string())),
        ] {
            let rendered = runtime_app_error(error).to_string();
            assert!(!rendered.contains(SECRET), "{rendered}");
        }
        let mount = public_mount_message(&MountError::Component(SECRET.to_string()));
        assert!(!mount.contains(SECRET), "{mount}");
    }
}
