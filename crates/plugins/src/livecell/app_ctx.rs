//! 页面组件与 Resource service 在 `App::run` 之前构造，构造期先持有这个句柄，`LivecellPlugin` 在 start 期填入本进程的 `AppCtx`，页面动作由此调用 Task、Event、Resident 与 push。
//! runtime 层不认识 kxed-core，桥因此放在 host adapter。

use crate::livecell::{into_live_error, LiveError, LiveResult};
use kxed_core::{AppCtx, AppErr, CallFailure};
use kxed_livecell::WarnWindow;
use std::future::Future;
use std::sync::{Arc, OnceLock};

/// 页面动作取得 `AppCtx` 的句柄，克隆共享同一个槽位。由 [`crate::livecell::LivecellPlugin::app_ctx`] 发放。
#[derive(Clone, Default)]
pub struct LivecellAppCtx(Arc<OnceLock<AppCtx>>);

impl LivecellAppCtx {
    /// `LivecellPlugin` start 之前（包括脱离 App 直接驱动 runtime 的测试）为 None。
    pub(crate) fn get(&self) -> Option<AppCtx> {
        self.0.get().cloned()
    }

    /// 未启动时按服务暂不可用回给页面：原因只进日志，浏览器看到固定文案。
    pub(crate) fn require(&self) -> LiveResult<AppCtx> {
        self.get()
            .ok_or_else(|| LiveError::unavailable("AppCtx is installed when LivecellPlugin starts"))
    }

    /// 页面动作调用 kxed 能力，结果直接 `?`：`self.app.call(|app| async move { app.submit(Export).await }).await?`。
    /// 失败只按进程级窗口记错误码与失败分类，`?` 在页面 `event` 里转成 `LiveError`，在 Fly Resource service 里转成 `ResourceError`。
    pub async fn call<T, E, F, Fut>(&self, call: F) -> Result<T, PageCallError>
    where
        F: FnOnce(AppCtx) -> Fut,
        Fut: Future<Output = Result<T, E>>,
        E: Into<AppErr>,
    {
        let app = self
            .require()
            .map_err(|error| PageCallError(PageCallFailure::NotStarted(error)))?;
        call(app).await.map_err(|error| {
            let error = error.into();
            log_call_failure(crate::livecell::error_response::redaction_window(), &error);
            PageCallError(PageCallFailure::Failed(error))
        })
    }

    pub(crate) fn install(&self, app: AppCtx) {
        let _ = self.0.set(app);
    }
}

impl std::fmt::Debug for LivecellAppCtx {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LivecellAppCtx")
            .field("installed", &self.0.get().is_some())
            .finish()
    }
}

/// [`LivecellAppCtx::call`] 的失败，只用来 `?`：转成 `LiveError` 时按 [`into_live_error`] 归类，Fly 下转成 `ResourceError` 时按 `into_resource_error` 归类。
#[non_exhaustive]
#[derive(Debug)]
pub struct PageCallError(pub(crate) PageCallFailure);

#[derive(Debug)]
pub(crate) enum PageCallFailure {
    NotStarted(LiveError),
    Failed(AppErr),
}

impl std::fmt::Display for PageCallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            PageCallFailure::NotStarted(_) => formatter.write_str("LivecellPlugin has not started"),
            PageCallFailure::Failed(error) => {
                write!(
                    formatter,
                    "kxed call failed: {}",
                    error.code().unwrap_or("-")
                )
            }
        }
    }
}

impl std::error::Error for PageCallError {}

impl From<PageCallError> for LiveError {
    fn from(error: PageCallError) -> Self {
        match error.0 {
            PageCallFailure::NotStarted(error) => error,
            PageCallFailure::Failed(error) => into_live_error(error),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livecell::{LiveErrorKind, LivecellPlugin, LivecellRuntime};
    use kxed_core::testing::PluginHarness;
    use kxed_core::Reject;

    #[tokio::test]
    async fn the_handle_is_filled_by_start_and_shares_the_process_state() {
        let plugin = LivecellPlugin::new();
        let handle = plugin.app_ctx();
        let early = handle.clone();
        assert!(handle.get().is_none());
        assert_eq!(
            handle.require().unwrap_err().kind(),
            LiveErrorKind::Unavailable
        );

        let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
        let app = early.require().unwrap();
        let installed = app.require_state::<LivecellRuntime>().unwrap();
        let provided = running.require_state::<LivecellRuntime>().unwrap();
        assert!(std::sync::Arc::ptr_eq(&installed, &provided));
        assert!(app.request_context().is_none());
        running.shutdown().await.unwrap();
    }

    async fn page_action(handle: &LivecellAppCtx, failure: Reject) -> LiveResult<u8> {
        handle
            .call(|_| async move { Err::<u8, _>(failure) })
            .await?;
        Ok(0)
    }

    #[tokio::test]
    async fn page_actions_turn_kxed_call_failures_into_live_errors_with_question_mark() {
        let idle = LivecellAppCtx::default();
        let error = page_action(&idle, Reject::NoRoute).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::Unavailable);

        let plugin = LivecellPlugin::new();
        let handle = plugin.app_ctx();
        let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
        let missing = page_action(&handle, Reject::NoRoute).await.unwrap_err();
        assert_eq!(missing.kind(), LiveErrorKind::NotFound);
        let busy = page_action(&handle, Reject::Busy).await.unwrap_err();
        assert_eq!(busy.kind(), LiveErrorKind::Unavailable);
        let value = handle.call(|_app| async { Ok::<_, AppErr>(7) }).await;
        assert_eq!(value.unwrap(), 7);
        running.shutdown().await.unwrap();
    }

    #[derive(Clone, Default)]
    struct Logged(Arc<std::sync::Mutex<Vec<String>>>);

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
        let display = PageCallError(PageCallFailure::Failed(error)).to_string();
        assert!(!display.contains("hunter2"), "{display}");
    }
}
