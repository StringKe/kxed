//! 全框架插件自报 trace 采集 SPI。各插件与运行时模块只依赖本模块声明面板、上报脱敏事件与聚合快照，
//! 无需依赖具体调试条实现；关闭态或非调试请求经原子快速路径直接跳过，零堆分配。

mod contributor;
mod injection;
pub mod redact;
mod session;
mod types;

#[cfg(test)]
mod tests;

pub use contributor::{TraceContributor, TraceRegistry};
pub use injection::{DebugBarInjection, DebugBarSummary};
pub use session::{
    current_injection, current_session, is_recording, propagate, record, record_log, record_span,
    record_with, scope, DebugTraceLimits, DebugTraceSession, DebugTraceSnapshot,
};
pub use types::{
    TraceColumnFormat, TraceColumnSpec, TraceEntry, TraceGroupSummary, TraceLogRecord,
    TracePanelAsset, TracePanelAssetKind, TracePanelCategory, TracePanelDescriptor,
    TracePanelSnapshot, TracePanelView, TraceSection, TraceSeverity, TraceSpanRecord,
    TraceSummaryCard, TraceThresholds, TraceWarning,
};
