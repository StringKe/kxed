use crate::runtime::*;
use crate::CommandError;

impl LivecellRuntime {
    /// panic 时 store 可能已写而 revision 与去重记录未写，留下的 page 会让同一 event_id 重发再执行一次副作用；
    /// 摘除后重发只得到 page 已回收，浏览器按 `page_gone` 重挂。
    pub(super) async fn retire_panicked(
        &self,
        page: &str,
        state: &mut PageState,
        stage: &'static str,
    ) -> RuntimeError {
        tracing::error!(target: "kxed::livecell", page = %page, stage, "livecell component panicked; retiring the page");
        if let Err(error) = self.retire_locked(page, state).await {
            tracing::warn!(target: "kxed::livecell", page = %page, error = %error, "livecell component drop failed after a panic");
        }
        RuntimeError::Component(format!("component panicked during {stage}"))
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
