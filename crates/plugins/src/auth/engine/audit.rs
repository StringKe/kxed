//! 授权全量审计接收器（默认 100% 记录 `authz_decision` 与 `authz_change`）。

use kxed_core::audit::{AuthzChangeEvent, AuthzDecisionEvent};
use parking_lot::Mutex;
use std::sync::Arc;

/// 授权审计事件接收器。
pub trait AuthzAuditSink: Send + Sync + 'static {
    /// 记录一次授权判定事件（`Allow` / `Deny` / `EvaluationError` 全部记录）。
    fn record_decision(&self, event: AuthzDecisionEvent);

    /// 记录一次授权模型或实体变更事件。
    fn record_change(&self, event: AuthzChangeEvent);
}

/// 默认基于 `tracing` 的结构化审计接收器。
#[derive(Clone, Debug, Default)]
pub struct TracingAuthzAuditSink;

impl AuthzAuditSink for TracingAuthzAuditSink {
    fn record_decision(&self, event: AuthzDecisionEvent) {
        let payload = serde_json::to_string(&event).unwrap_or_default();
        tracing::info!(
            target: "kxed::audit::authz_decision",
            kind = %event.kind,
            principal = %event.principal,
            action = %event.action,
            outcome = ?event.outcome,
            reason_code = %event.reason_code,
            duration_us = event.duration_us,
            payload = %payload,
            "authz decision"
        );
    }

    fn record_change(&self, event: AuthzChangeEvent) {
        let payload = serde_json::to_string(&event).unwrap_or_default();
        tracing::info!(
            target: "kxed::audit::authz_change",
            kind = %event.kind,
            change_kind = ?event.change_kind,
            actor_type = %event.actor_type,
            target = %event.target,
            reason = %event.reason,
            payload = %payload,
            "authz change"
        );
    }
}

/// 内存审计接收器，供单元测试与诊断断言使用。
#[derive(Clone, Debug, Default)]
pub struct MemoryAuthzAuditSink {
    decisions: Arc<Mutex<Vec<AuthzDecisionEvent>>>,
    changes: Arc<Mutex<Vec<AuthzChangeEvent>>>,
}

impl MemoryAuthzAuditSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decisions(&self) -> Vec<AuthzDecisionEvent> {
        self.decisions.lock().clone()
    }

    pub fn changes(&self) -> Vec<AuthzChangeEvent> {
        self.changes.lock().clone()
    }

    pub fn clear(&self) {
        self.decisions.lock().clear();
        self.changes.lock().clear();
    }
}

impl AuthzAuditSink for MemoryAuthzAuditSink {
    fn record_decision(&self, event: AuthzDecisionEvent) {
        self.decisions.lock().push(event);
    }

    fn record_change(&self, event: AuthzChangeEvent) {
        self.changes.lock().push(event);
    }
}
