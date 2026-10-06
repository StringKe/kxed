use crate::storage::TaskLease;
use kxed_core::TraceContext;

/// 一次执行的 trace 来源：`parent` 是提交时的上下文，`claim` 是持久记录被本进程领取时建的 span。
/// 执行 span 以 `parent` 为父节点并 link 到 `claim`，提交、领取与执行在导出端连成一条链。
#[derive(Clone, Default)]
pub(crate) struct RunTrace {
    parent: Option<TraceContext>,
    claim: Option<tracing::Span>,
}

impl RunTrace {
    pub(crate) fn submitted() -> Self {
        Self {
            parent: kxed_core::trace::current(),
            claim: None,
        }
    }

    pub(crate) fn claimed(parent: Option<TraceContext>, lease: &TaskLease) -> Self {
        let claim = tracing::info_span!(
            "task.claim",
            task_id = %lease.id,
            generation = lease.generation
        );
        Self {
            parent,
            claim: Some(claim),
        }
    }

    pub(crate) fn remote(parent: Option<[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>) -> Self {
        Self {
            parent: parent.map(|bytes| TraceContext::from_bytes(&bytes)),
            claim: None,
        }
    }

    /// 没有安装 trace 导出时 `instrument` 返回 `None`，仍建一个本地 span，日志照样带上执行范围。
    pub(crate) fn run_span(&self) -> tracing::Span {
        let span = self
            .parent
            .as_ref()
            .and_then(|parent| kxed_core::trace::instrument(parent, "task.run"))
            .unwrap_or_else(|| tracing::info_span!("task.run"));
        if let Some(claim) = &self.claim {
            span.follows_from(claim);
        }
        span
    }
}
