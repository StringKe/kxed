//! 运维页面：Task 队列、死信、请求记录与操作审计日志。Fly 不依赖 `kxed-runtime` 与 `kxed-plugins`，数据经 [`QueueAdmin`]、[`RequestLog`] 与 [`AuditLogSource`] 取得，由宿主注入，页面经 `procedures()` 槽位调用宿主 procedure；本页范围只由 `Operators` 登记的运维动作显示与否决定，判定在 `gate.rs`。

mod admin;
mod audit;
mod audit_log;
mod dead_letters;
mod gate;
mod queues;
mod request_log;
mod requests;
#[cfg(test)]
pub(crate) mod tests;

pub use admin::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
pub use audit::{
    AuditHistoryAuthorizer, AuditLogResource, RecordAuditHistoryResource, audit_entity_candidates,
    audit_history_relation,
};
pub use audit_log::{
    AuditActionLabelResolver, AuditActorBatchResolver, AuditActorMatch, AuditChangeView,
    AuditExtraColumnExtractor, AuditExtraColumnKind, AuditLogExtraColumn, AuditLogFilter,
    AuditLogPresenter, AuditLogRecord, AuditLogSort, AuditLogSortColumn, AuditLogSource,
    AuditSubjectBatchResolver, audit_change_view,
};
pub use dead_letters::DeadLettersResource;
pub use queues::QueuesResource;
pub use request_log::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};
pub use requests::RequestsResource;
