use crate::runtime::{LivecellRuntime, MountError, PageCell, PageState, RuntimeError};
use crate::{ClientKind, CommandError, EventCtx, LiveError, LiveErrorKind};
use std::sync::atomic::Ordering;
use tokio::time::Instant;

/// 字段已落地后组件返回的错误：持页锁时只记下，释放页锁后由 `handle` 按窗口输出。
pub(in crate::runtime) struct WrittenFieldFailure {
    pub(super) operation: usize,
    pub(super) target: String,
    pub(super) error: LiveError,
}

impl LivecellRuntime {
    /// 用户可见类别是业务结论，只记 debug；依赖故障与内部错误按窗口合并成 warn。
    pub(super) fn warn_written_failure(&self, failure: WrittenFieldFailure) {
        if failure.error.kind().is_public() {
            tracing::debug!(target: "kxed::livecell", operation = failure.operation, command_target = %failure.target, code = failure.error.code(), "livecell component rejected a written field update");
            return;
        }
        if let Some(suppressed) = self.inner.counters.component_warnings.admit() {
            tracing::warn!(
                target: "kxed::livecell",
                operation = failure.operation,
                command_target = %failure.target,
                error = %failure.error,
                suppressed,
                "livecell component failed after a written field update"
            );
        }
    }
}

/// 带字段的 `Invalid` 写进字段校验信息，表单在字段旁显示文案；返回是否已按字段校验处理。
pub(super) fn add_field_error(ctx: &mut EventCtx<'_>, failure: &LiveError) -> bool {
    if failure.kind() != LiveErrorKind::Invalid || failure.fields().is_empty() {
        return false;
    }
    for (field, messages) in failure.fields() {
        for message in messages {
            ctx.add_error(field.clone(), message.clone());
        }
    }
    true
}

impl LivecellRuntime {
    /// panic 时 store 或组件内部可能已写而 revision 与去重记录未写，留下的 page 会让同一 event_id 重发再执行一次副作用；
    /// query 与授权同样可能半途改了组件内部状态。摘除后重发只得到 page 已回收，浏览器按 `page_gone` 重挂。
    pub(super) async fn retire_panicked(
        &self,
        page: &str,
        state: &mut PageState,
        kind: ClientKind,
    ) -> RuntimeError {
        tracing::error!(target: "kxed::livecell", page = %page, kind = ?kind, "livecell component panicked; retiring the page");
        if !state.retired {
            if let Err(error) = self
                .retire_locked_until(page, state, Some(Instant::now()))
                .await
            {
                tracing::warn!(target: "kxed::livecell", page = %page, error = %error, "livecell component drop failed after a panic");
            }
        }
        RuntimeError::Component(LiveError::internal(format!(
            "component panicked during a {kind:?} command"
        )))
    }
}

impl LivecellRuntime {
    /// 超时时组件可能停在任意一步，store 与内部状态都不可信：与 panic 同样摘除 page，重发得到 page 已回收；当前命令回可重试的 Busy。
    pub(super) async fn retire_timed_out(
        &self,
        page: &str,
        state: &mut PageState,
        kind: ClientKind,
    ) -> RuntimeError {
        let dropped = if state.retired {
            Ok(Vec::new())
        } else {
            self.retire_locked_until(page, state, Some(Instant::now()))
                .await
        };
        self.record_command_timeout(page, kind, dropped.err());
        RuntimeError::Busy {
            resource: "page command deadline",
        }
    }

    /// 命令、connect 与上传凭据校验等页锁都以 `command_timeout` 为界。期限内没有拿到时持锁的命令仍在跑，由它自己的期限收尾，这里只拒绝等锁者，page 不摘除。
    pub(in crate::runtime) async fn lock_bounded<'a>(
        &self,
        cell: &'a PageCell,
        page: &str,
    ) -> Result<tokio::sync::MutexGuard<'a, PageState>, RuntimeError> {
        let deadline = Instant::now() + self.inner.config.command_timeout;
        self.lock_until(cell, page, deadline).await
    }

    pub(in crate::runtime) async fn lock_until<'a>(
        &self,
        cell: &'a PageCell,
        page: &str,
        deadline: Instant,
    ) -> Result<tokio::sync::MutexGuard<'a, PageState>, RuntimeError> {
        if let Ok(state) = cell.try_lock() {
            return Ok(state);
        }
        match tokio::time::timeout_at(deadline, cell.lock()).await {
            Ok(state) => Ok(state),
            Err(_) => Err(self.lock_timed_out(page)),
        }
    }

    pub(in crate::runtime) fn lock_timed_out(&self, page: &str) -> RuntimeError {
        let counters = &self.inner.counters;
        counters
            .command_lock_timeouts
            .fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = counters.timeout_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, timeout_ms = self.inner.config.command_timeout.as_millis() as u64, suppressed, "livecell command waited past its deadline for the page lock");
        }
        RuntimeError::Busy {
            resource: "page command deadline",
        }
    }

    /// 拿到页锁时余量已不到一半：与等锁超时同计 `command_lock_timeouts`，page 不动。
    pub(super) fn queued_past_half_deadline(&self, page: &str) -> RuntimeError {
        let counters = &self.inner.counters;
        counters
            .command_lock_timeouts
            .fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = counters.timeout_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, timeout_ms = self.inner.config.command_timeout.as_millis() as u64, suppressed, "livecell command spent over half its deadline waiting for the page lock and was not executed");
        }
        RuntimeError::Busy {
            resource: "page command deadline",
        }
    }

    fn record_command_timeout(
        &self,
        page: &str,
        kind: ClientKind,
        drop_error: Option<RuntimeError>,
    ) {
        let counters = &self.inner.counters;
        counters.command_timeouts.fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = counters.timeout_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, kind = ?kind, timeout_ms = self.inner.config.command_timeout.as_millis() as u64, error = drop_error.as_ref().map(tracing::field::display), suppressed, "livecell command exceeded its deadline");
        }
    }
}

pub(super) fn field_limit_error(
    limit: crate::store::FieldLimit,
    operation_index: usize,
) -> CommandError {
    let (resource, limit) = match limit {
        crate::store::FieldLimit::Path => ("field path", crate::MAX_FIELD_INDEX),
        crate::store::FieldLimit::Bytes(limit) => ("field store bytes", limit),
        crate::store::FieldLimit::Items => ("field items", crate::MAX_FIELD_INDEX + 1),
    };
    CommandError::resource_limit(resource, limit, operation_index)
}

pub(super) fn runtime_command_error(
    runtime_error: RuntimeError,
    operation_count: usize,
    prior: Option<CommandError>,
) -> CommandError {
    match runtime_error {
        RuntimeError::ResourceLimit { resource, limit }
        | RuntimeError::Navigation(MountError::ResourceLimit { resource, limit }) => {
            CommandError::resource_limit(resource, limit, operation_count)
        }
        error => CommandError::finalization_error(&error, operation_count, prior),
    }
}
