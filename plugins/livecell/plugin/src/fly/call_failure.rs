use crate::LivecellAppCtx;
use axum::http::StatusCode;
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass};
use kxed_livecell::WarnWindow;
use kxed_livecell_fly::{ResourceError, ResourceErrorKind};
use std::future::Future;

impl LivecellAppCtx {
    /// Resource service 里调用 kxed 能力，结果直接 `?`：`self.app.call(|app| async move { app.submit(Export).await }).await?`。
    /// 失败只按进程级窗口记错误码与失败分类，页面按 [`resource_error_of`] 的种类显示 Fly 内置文案；`LivecellPlugin` 未启动时是 `Failed`。
    pub async fn call<T, E, F, Fut>(&self, call: F) -> Result<T, ResourceError>
    where
        F: FnOnce(AppCtx) -> Fut,
        Fut: Future<Output = Result<T, E>>,
        E: Into<AppErr>,
    {
        let app = self.require()?;
        call(app).await.map_err(|error| {
            let error = error.into();
            log_call_failure(crate::errors::redaction_window(), &error);
            resource_error_of(error)
        })
    }
}

/// 不写错误原文：`DbErr` 这类错误的原文可能带连接串与 SQL，它们的类别与错误码已由 core 的转换记录。
fn log_call_failure(warnings: &WarnWindow, error: &AppErr) {
    if let Some(suppressed) = warnings.admit() {
        tracing::warn!(
            target: "kxed::livecell",
            code = error.code().unwrap_or("-"),
            class = ?error.class(),
            status = error.status().as_u16(),
            may_have_executed = error.may_have_executed(),
            suppressed,
            "livecell page action call failed"
        );
    }
}

/// 页面动作调用 kxed 能力失败时的 Resource 失败，按 [`CallFailure::class`]（与 Task、durable 订阅同一判定）：`NotExecuted` 是 `Failed`，
/// `Indeterminate` 是 `Unconfirmed`（可能已生效，重提前先核对），`Settled` 按状态码归到 NotFound、Denied、Conflict、Invalid，
/// 5xx 在 `may_have_executed` 时归 `Unconfirmed`、否则归 `Failed`。文案用 Fly 内置的通用文案、按 page locale 显示，不带错误原文。
pub fn resource_error_of(error: impl Into<AppErr>) -> ResourceError {
    let error = error.into();
    ResourceError::operation(kind_of(&error))
}

fn kind_of(error: &AppErr) -> ResourceErrorKind {
    match error.class() {
        FailureClass::NotExecuted => ResourceErrorKind::Failed,
        FailureClass::Indeterminate => ResourceErrorKind::Unconfirmed,
        FailureClass::Settled => match error.status() {
            StatusCode::NOT_FOUND | StatusCode::GONE => ResourceErrorKind::NotFound,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ResourceErrorKind::Denied,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => ResourceErrorKind::Conflict,
            status if status.is_client_error() => ResourceErrorKind::Invalid,
            _ if error.may_have_executed() => ResourceErrorKind::Unconfirmed,
            _ => ResourceErrorKind::Failed,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{app_err_of, Reject};
    use kxed_livecell::Locale;

    #[derive(Debug)]
    struct Outcome(FailureClass, bool);

    impl std::fmt::Display for Outcome {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("storage at 10.0.0.7 timed out")
        }
    }

    impl std::error::Error for Outcome {}

    impl CallFailure for Outcome {
        fn code(&self) -> &'static str {
            "outcome"
        }

        fn class(&self) -> FailureClass {
            self.0
        }

        fn may_have_executed(&self) -> bool {
            self.1
        }
    }

    #[tokio::test]
    async fn page_actions_turn_kxed_call_failures_into_resource_errors() {
        let idle = LivecellAppCtx::default();
        let error = idle.call(|_| async { Ok::<_, AppErr>(()) }).await;
        assert_eq!(error.unwrap_err().kind(), ResourceErrorKind::Failed);

        let plugin = crate::LivecellPlugin::new();
        let handle = plugin.app_ctx();
        let mut running = kxed_core::testing::PluginHarness::new()
            .plugin(plugin)
            .boot()
            .await
            .unwrap();
        let missing = handle
            .call(|_| async { Err::<(), _>(Reject::NoRoute) })
            .await;
        assert_eq!(missing.unwrap_err().kind(), ResourceErrorKind::NotFound);
        let value = handle.call(|_app| async { Ok::<_, AppErr>(7) }).await;
        assert_eq!(value.unwrap(), 7);
        running.shutdown().await.unwrap();
    }

    #[derive(Clone, Default)]
    struct Logged(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl tracing::field::Visit for Logged {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            let entry = format!("{}={value:?}", field.name());
            self.0.lock().unwrap().push(entry);
        }
    }

    impl tracing::Subscriber for Logged {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut self.clone());
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// 原文可能带连接串，日志只有错误码与分类；同一窗口内的后续失败合并进 suppressed，不逐次写。
    #[test]
    fn a_failed_call_logs_the_code_and_class_without_the_cause() {
        const SECRET: &str = "postgres://user:hunter2@db.internal:5432";
        let logged = Logged::default();
        let window = WarnWindow::default();
        let error = AppErr::internal(SECRET);
        tracing::subscriber::with_default(logged.clone(), || {
            kxed_core::testing::pin_callsite_interest();
            log_call_failure(&window, &error);
            log_call_failure(&window, &error);
        });
        let logged = logged.0.lock().unwrap().join(" ");
        assert!(!logged.contains("hunter2"), "{logged}");
        let messages = logged.matches("livecell page action call failed");
        assert_eq!(messages.count(), 1, "{logged}");
        assert!(logged.contains("class=Indeterminate"), "{logged}");
        assert!(logged.contains("status=500"), "{logged}");
    }

    #[test]
    fn the_failure_class_decides_between_retry_and_check_first() {
        let commit_unknown = app_err_of(
            &Outcome(FailureClass::Indeterminate, true),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        let unknown = resource_error_of(commit_unknown);
        assert_eq!(unknown.kind(), ResourceErrorKind::Unconfirmed);
        assert!(!unknown.message().contains("10.0.0.7"), "{unknown}");
        let zh = Locale::parse("zh-CN").unwrap();
        assert_eq!(
            unknown.localized_message(&zh),
            "操作可能已经生效，请先核对结果再重试。"
        );

        let busy = resource_error_of(Reject::Busy);
        assert_eq!(busy.kind(), ResourceErrorKind::Failed);
    }

    #[test]
    fn server_errors_that_may_have_executed_ask_to_check_first() {
        let cases = [
            (
                Outcome(FailureClass::Settled, true),
                ResourceErrorKind::Unconfirmed,
            ),
            (
                Outcome(FailureClass::Settled, false),
                ResourceErrorKind::Failed,
            ),
        ];
        for (outcome, kind) in cases {
            let error = app_err_of(&outcome, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(resource_error_of(error).kind(), kind, "{outcome:?}");
        }
        assert_eq!(
            resource_error_of(AppErr::internal("connection reset")).kind(),
            ResourceErrorKind::Unconfirmed
        );
        let rewrapped = app_err_of(
            &AppErr::internal("connection reset"),
            StatusCode::INTERNAL_SERVER_ERROR,
        );
        assert_eq!(
            resource_error_of(rewrapped).kind(),
            ResourceErrorKind::Unconfirmed
        );
    }

    #[test]
    fn settled_failures_follow_their_status() {
        let cases = [
            (StatusCode::NOT_FOUND, ResourceErrorKind::NotFound),
            (StatusCode::FORBIDDEN, ResourceErrorKind::Denied),
            (StatusCode::UNAUTHORIZED, ResourceErrorKind::Denied),
            (StatusCode::CONFLICT, ResourceErrorKind::Conflict),
            (StatusCode::UNPROCESSABLE_ENTITY, ResourceErrorKind::Invalid),
            (StatusCode::PAYLOAD_TOO_LARGE, ResourceErrorKind::Invalid),
        ];
        for (status, kind) in cases {
            let error = app_err_of(&Outcome(FailureClass::Settled, false), status);
            assert_eq!(resource_error_of(error).kind(), kind, "{status}");
        }
        assert_eq!(
            resource_error_of(Reject::NoRoute).kind(),
            ResourceErrorKind::NotFound
        );
        let gateway = AppErr::new(StatusCode::GATEWAY_TIMEOUT, "upstream");
        assert_eq!(
            resource_error_of(gateway).kind(),
            ResourceErrorKind::Unconfirmed
        );
    }
}
