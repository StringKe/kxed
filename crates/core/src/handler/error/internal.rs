use super::{AppErr, Failure};
use crate::FailureClass;
use kxed_utils::log_gate::KeyedLogWindow;
use std::panic::Location;
use std::sync::LazyLock;
use std::time::Instant;

static INTERNAL_ERRORS: LazyLock<KeyedLogWindow<&'static Location<'static>>> =
    LazyLock::new(KeyedLogWindow::default_window);

/// 响应体都固定为 `internal error` 的 500：分类按服务端能确定的程度从 `Indeterminate` 到未执行的 `Settled`。
impl AppErr {
    /// 500，响应体固定为 `internal error`；`detail` 只写 `error` 级日志（按调用点限频），命令进程经 [`Self::internal_cause`] 显示它。
    /// 要把文案发给客户端时写 `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, ..)`。
    #[track_caller]
    pub fn internal(detail: impl std::fmt::Display) -> Self {
        let caller = Location::caller();
        let detail = detail.to_string();
        if let Some(suppressed) = INTERNAL_ERRORS.admit(caller, Instant::now()) {
            tracing::error!(error = %detail, at = %caller, suppressed, "handler internal error");
        }
        Self::hidden(detail)
    }

    /// 接线与开发期用法错误（缺 plugin、缺登记、缺 `app.key`、service 类型不对、模板名写错、路由与提取器不符）：响应与日志同 [`Self::internal`]，重试也不会变、这次调用什么都没执行，分类是 `Settled` 且未执行，幂等重试与 Fly 页面不会把它当成「可能已经生效」。
    #[track_caller]
    pub fn wiring(detail: impl std::fmt::Display) -> Self {
        Self::internal(detail).settled(false)
    }

    /// 服务端自己持有的数据违反不变量（库里读出的租户为空或超长、认证方给出的 subject 不合规则）：响应与日志同 [`Self::internal`]，重试读到同一份数据，所以是 `Settled`；之前的写入可能已经提交，`may_have_executed()` 为真。
    #[track_caller]
    pub fn invariant(detail: impl std::fmt::Display) -> Self {
        Self::internal(detail).settled(true)
    }

    pub(super) fn settled(mut self, executed: bool) -> Self {
        self.failure = Some(Failure {
            class: FailureClass::Settled,
            executed,
        });
        self
    }
}
