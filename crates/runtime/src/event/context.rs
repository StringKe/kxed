use std::future::Future;
use std::sync::Arc;

/// 默认最大事件级联跳数，阻止 `#[on(E)]` 相互触发导致的循环放大。
pub const DEFAULT_MAX_EVENT_HOPS: u8 = 8;

/// 允许配置的最大事件级联跳数上限（与 `kxed_core::event_bus::MAX_ALLOWED_EVENT_HOPS` 对齐）。
pub const MAX_ALLOWED_EVENT_HOPS: u8 = 32;

/// 进程内事件级联传播上下文：携带当前跳数、关联标识与因果标识。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventPropagation {
    /// 当前调用栈已跨越的事件订阅跳数（应用顶层为 0）。
    pub hop_depth: u8,
    /// 贯穿整条事件链路的关联标识。
    pub correlation_id: Option<Arc<str>>,
    /// 触发当前事件的直接上游因果标识。
    pub causation_id: Option<Arc<str>>,
}

impl EventPropagation {
    /// 构造应用顶层（跳数为 0）的默认传播上下文。
    pub fn root() -> Self {
        Self::default()
    }

    /// 构造跨节点入站事件的传播上下文（初始跳数为 1）。
    pub fn remote_hop() -> Self {
        Self {
            hop_depth: 1,
            correlation_id: None,
            causation_id: None,
        }
    }

    /// 显式设置整条链路的关联标识。
    #[must_use]
    pub fn with_correlation_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    /// 显式设置直接上游因果标识。
    #[must_use]
    pub fn with_causation_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.causation_id = Some(id.into());
        self
    }

    /// 进入下一跳订阅者时递增跳数并保留关联上下文；未指定因果标识时回退记录上游事件名。
    #[must_use]
    pub fn next_hop(&self, event_name: &str) -> Self {
        Self {
            hop_depth: self.hop_depth.saturating_add(1),
            correlation_id: self.correlation_id.clone(),
            causation_id: self
                .causation_id
                .clone()
                .or_else(|| Some(Arc::from(event_name))),
        }
    }

    /// 将调用方显式覆写的关联/因果标识合并到当前传播上下文，保持现有跳数不变。
    pub(crate) fn merge_overrides(
        &self,
        correlation_id: Option<&str>,
        causation_id: Option<&str>,
    ) -> Self {
        Self {
            hop_depth: self.hop_depth,
            correlation_id: correlation_id
                .map(Arc::from)
                .or_else(|| self.correlation_id.clone()),
            causation_id: causation_id
                .map(Arc::from)
                .or_else(|| self.causation_id.clone()),
        }
    }
}

tokio::task_local! {
    static EVENT_PROPAGATION: EventPropagation;
}

/// 读取当前异步任务上的事件传播上下文；不在事件上下文内时返回默认零跳上下文。
pub fn current_event_propagation() -> EventPropagation {
    EVENT_PROPAGATION.try_with(Clone::clone).unwrap_or_default()
}

/// 读取当前调用栈已跨越的事件跳数（应用顶层为 0）。
pub fn current_event_hop_depth() -> u8 {
    EVENT_PROPAGATION
        .try_with(|propagation| propagation.hop_depth)
        .unwrap_or(0)
}

/// 在给定事件传播上下文中执行异步 future。
pub async fn within_event_propagation<F: Future>(
    propagation: EventPropagation,
    future: F,
) -> F::Output {
    EVENT_PROPAGATION.scope(propagation, future).await
}

/// 在给定事件传播上下文中执行同步闭包（供无异步扇出路径捕获关联与因果标识）。
pub fn sync_within_event_propagation<R>(
    propagation: EventPropagation,
    action: impl FnOnce() -> R,
) -> R {
    EVENT_PROPAGATION.sync_scope(propagation, action)
}
