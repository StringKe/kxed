use crate::task::storage::TaskLease;
use crate::task::TaskId;
use kxed_core::TraceContext;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// 一次执行的来源：`parent` 是提交时的上下文，`claim` 是持久记录被本进程领取时建的 span，`ready` 是这次 attempt 可以开始的时刻。
/// 执行 span 以 `parent` 为父节点并 link 到 `claim`，提交、领取与执行在导出端连成一条链；worker 开始执行时按 `ready` 记队列等待。
#[derive(Clone, Default)]
pub(crate) struct RunTrace {
    parent: Option<TraceContext>,
    claim: Option<tracing::Span>,
    ready: Option<Ready>,
    request_id: Option<String>,
}

/// 持久记录可能由别的进程接纳，本机 `Instant` 无从换算，只能用存储写下的墙钟毫秒。
#[derive(Clone, Copy)]
enum Ready {
    Local(Instant),
    Stored { unix_ms: i64 },
}

impl RunTrace {
    pub(crate) fn submitted(due: Instant) -> Self {
        Self {
            parent: kxed_core::trace::current(),
            claim: None,
            ready: Some(Ready::Local(due)),
            request_id: kxed_core::audit::current_request_id(),
        }
    }

    /// 持久记录的 request id 在信封里，领取后由执行方补上。
    pub(crate) fn with_request_id(mut self, request_id: Option<String>) -> Self {
        self.request_id = request_id;
        self
    }

    pub(crate) fn claimed(
        parent: Option<TraceContext>,
        lease: &TaskLease,
        due_unix_ms: i64,
    ) -> Self {
        let claim = tracing::info_span!(
            "task.claim",
            task_id = %lease.id,
            generation = lease.generation
        );
        Self {
            parent,
            claim: Some(claim),
            ready: Some(Ready::Stored {
                unix_ms: due_unix_ms,
            }),
            request_id: None,
        }
    }

    pub(crate) fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    pub(crate) fn remote(
        parent: Option<[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>,
        request_id: Option<String>,
    ) -> Self {
        Self {
            parent: parent.map(|bytes| TraceContext::from_bytes(&bytes)),
            claim: None,
            ready: None,
            request_id,
        }
    }

    pub(crate) fn retry_at(&mut self, due: Instant) {
        self.ready = Some(Ready::Local(due));
    }

    /// 存储时钟与本机墙钟有偏差时可能算出负值，截为零。没有记下时刻的内部接纳返回 `None`，由调用方取接纳时刻。
    pub(crate) fn queue_wait(&self) -> Option<Duration> {
        Some(match self.ready? {
            Ready::Local(due) => Instant::now().saturating_duration_since(due),
            Ready::Stored { unix_ms } => {
                let millis = Duration::from_millis(u64::try_from(unix_ms).unwrap_or(0));
                let now = SystemTime::now();
                UNIX_EPOCH
                    .checked_add(millis)
                    .map_or(Duration::ZERO, |due| {
                        now.duration_since(due).unwrap_or_default()
                    })
            }
        })
    }

    /// `task.run` 承接 trace 父节点；字段放在子 span `task.attempt` 上，导出钩子建的父 span 不认识这些字段。
    /// 没有安装 trace 导出时 `instrument` 返回 `None`，仍建本地 span，日志照样带上执行范围。
    pub(crate) fn run_span(&self, task: &str, task_id: TaskId, attempt: u32) -> tracing::Span {
        let run = self
            .parent
            .as_ref()
            .and_then(|parent| kxed_core::trace::instrument(parent, "task.run"))
            .unwrap_or_else(|| tracing::info_span!("task.run"));
        if let Some(claim) = &self.claim {
            run.follows_from(claim);
        }
        let attempt_span = tracing::info_span!(
            parent: &run,
            "task.attempt",
            task,
            task_id = %task_id,
            attempt,
            request_id = tracing::field::Empty
        );
        if let Some(request_id) = &self.request_id {
            attempt_span.record("request_id", request_id.as_str());
        }
        attempt_span
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_due_ahead_of_the_local_clock_waits_zero() {
        let ahead = SystemTime::now() + Duration::from_secs(3_600);
        let millis = ahead.duration_since(UNIX_EPOCH).unwrap().as_millis();
        let trace = RunTrace {
            ready: Some(Ready::Stored {
                unix_ms: i64::try_from(millis).unwrap(),
            }),
            ..RunTrace::default()
        };
        assert_eq!(trace.queue_wait(), Some(Duration::ZERO));
    }

    #[test]
    fn a_stored_due_in_the_past_counts_from_that_moment() {
        let behind = SystemTime::now() - Duration::from_secs(90);
        let millis = behind.duration_since(UNIX_EPOCH).unwrap().as_millis();
        let trace = RunTrace {
            ready: Some(Ready::Stored {
                unix_ms: i64::try_from(millis).unwrap(),
            }),
            ..RunTrace::default()
        };
        assert!(trace.queue_wait().unwrap() >= Duration::from_secs(90));
    }

    #[test]
    fn an_internal_admission_leaves_the_wait_to_the_caller() {
        assert_eq!(RunTrace::default().queue_wait(), None);
    }
}
