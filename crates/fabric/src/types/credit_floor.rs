use super::{
    KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_EVENT,
    KIND_PLUGIN_SESSION, KIND_RESIDENT_NOTIFY, KIND_TASK_SETTLE,
};

/// 可被洪泛耗尽 session 出站信用的 kind：扇出类一次调用对每个活成员各占一条，
/// 用户、会话与 Resident notify 由业务流量直接驱动；都必须给控制面与 Resident call 留地板。
pub const fn is_credit_floor_kind(kind: u16) -> bool {
    matches!(
        kind,
        KIND_BROADCAST
            | KIND_BROADCAST_EVENT
            | KIND_EVENT
            | KIND_TASK_SETTLE
            | KIND_CONNECTION_PUSH
            | KIND_CONNECTION_EVENT
            | KIND_PLUGIN_SESSION
            | KIND_RESIDENT_NOTIFY
    )
}
