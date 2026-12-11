use super::{AuthzAuditRow, SqlAuthzAuditSink};
use crate::seaorm::audit::history::{
    write_log_to, AuditLogQuery, AuditLogStore, AuditTables, LogLine,
};
use kxed_core::audit::{
    Actor, AuthzChangeEvent, AuthzDecisionEvent, AuthzDecisionOutcome, AUDIT_KIND_AUTHZ_CHANGE,
    AUDIT_KIND_AUTHZ_DECISION,
};
use kxed_core::auth::AuthzError;
use sea_orm::ConnectionTrait;

impl SqlAuthzAuditSink {
    /// 在指定连接或事务上写入一条 `authz_decision` 到默认审计日志表。
    pub async fn record_decision_on<C: ConnectionTrait>(
        conn: &C,
        event: &AuthzDecisionEvent,
    ) -> Result<(), AuthzError> {
        Self::record_decision_on_tables(conn, &AuditTables::default(), event).await
    }

    /// 在指定连接或事务上写入一条 `authz_decision` 到指定 [`AuditTables`]。
    pub async fn record_decision_on_tables<C: ConnectionTrait>(
        conn: &C,
        tables: &AuditTables,
        event: &AuthzDecisionEvent,
    ) -> Result<(), AuthzError> {
        let prepared = prepare_decision(event)?;
        write_log_to(conn, tables, prepared.as_line())
            .await
            .map_err(|err| AuthzError::Unavailable(format!("insert authz_decision failed: {err}")))
    }

    /// 在指定连接或事务上写入一条 `authz_change` 到默认审计日志表（供 `SqlEntityStore` 同事务落库）。
    pub async fn record_change_on<C: ConnectionTrait>(
        conn: &C,
        event: &AuthzChangeEvent,
    ) -> Result<(), AuthzError> {
        Self::record_change_on_tables(conn, &AuditTables::default(), event).await
    }

    /// 在指定连接或事务上写入一条 `authz_change` 到指定 [`AuditTables`]。
    pub async fn record_change_on_tables<C: ConnectionTrait>(
        conn: &C,
        tables: &AuditTables,
        event: &AuthzChangeEvent,
    ) -> Result<(), AuthzError> {
        let prepared = prepare_change(event)?;
        write_log_to(conn, tables, prepared.as_line())
            .await
            .map_err(|err| AuthzError::Unavailable(format!("insert authz_change failed: {err}")))
    }

    /// 直接异步写入一条 `authz_decision` 审计记录。
    pub async fn record_decision_async(
        &self,
        event: &AuthzDecisionEvent,
    ) -> Result<(), AuthzError> {
        write_decision_to_store(&*self.inner.store, event).await
    }

    /// 直接异步写入一条 `authz_change` 审计记录。
    pub async fn record_change_async(&self, event: &AuthzChangeEvent) -> Result<(), AuthzError> {
        write_change_to_store(&*self.inner.store, event).await
    }

    /// 按 `kind` 查询最近 `limit` 条审计原始行（按 `id ASC` 返回）。
    pub async fn query_by_kind(
        &self,
        kind: &str,
        limit: u64,
    ) -> Result<Vec<AuthzAuditRow>, AuthzError> {
        let rows = self
            .inner
            .store
            .query(AuditLogQuery {
                kind: Some(kind.to_owned()),
                limit: Some(limit.min(i64::MAX as u64)),
                ..AuditLogQuery::default()
            })
            .await
            .map_err(|err| AuthzError::Unavailable(format!("query authz audit failed: {err}")))?;

        let mut out: Vec<AuthzAuditRow> = rows
            .into_iter()
            .map(|entry| AuthzAuditRow {
                id: entry.id,
                kind: entry.kind,
                subject: entry.subject,
                subject_id: entry.subject_id,
                tenant_id: entry.tenant_id.unwrap_or_default(),
                action: entry.action,
                changes_json: entry.changes.to_string(),
                actor_type: entry.actor_type,
                actor_id: entry.actor_id.unwrap_or_default(),
            })
            .collect();
        out.reverse();
        Ok(out)
    }

    /// 查询已落库的 `authz_decision` 事件列表。
    pub async fn query_decisions(&self, limit: u64) -> Result<Vec<AuthzDecisionEvent>, AuthzError> {
        let rows = self.query_by_kind(AUDIT_KIND_AUTHZ_DECISION, limit).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let evt: AuthzDecisionEvent =
                serde_json::from_str(&row.changes_json).map_err(|err| {
                    AuthzError::Internal(format!("deserialize authz_decision payload: {err}"))
                })?;
            out.push(evt);
        }
        Ok(out)
    }

    /// 查询已落库的 `authz_change` 事件列表。
    pub async fn query_changes(&self, limit: u64) -> Result<Vec<AuthzChangeEvent>, AuthzError> {
        let rows = self.query_by_kind(AUDIT_KIND_AUTHZ_CHANGE, limit).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let evt: AuthzChangeEvent = serde_json::from_str(&row.changes_json).map_err(|err| {
                AuthzError::Internal(format!("deserialize authz_change payload: {err}"))
            })?;
            out.push(evt);
        }
        Ok(out)
    }
}

pub(super) struct PreparedLine {
    kind: &'static str,
    subject: String,
    subject_id: String,
    tenant_id: String,
    action: String,
    changes: serde_json::Value,
    actor: Actor,
}

impl PreparedLine {
    pub(super) fn as_line(&self) -> LogLine<'_> {
        LogLine {
            kind: self.kind,
            subject: &self.subject,
            subject_id: &self.subject_id,
            tenant_id: &self.tenant_id,
            action: &self.action,
            changes: self.changes.clone(),
            actor: &self.actor,
        }
    }
}

pub(super) fn prepare_decision(event: &AuthzDecisionEvent) -> Result<PreparedLine, AuthzError> {
    let changes = serde_json::to_value(event)
        .map_err(|err| AuthzError::Internal(format!("serialize authz_decision: {err}")))?;
    let action = match event.outcome {
        AuthzDecisionOutcome::Allow => "allow",
        AuthzDecisionOutcome::Deny => "deny",
        AuthzDecisionOutcome::EvaluationError => "evaluation_error",
    };
    let subject = truncate_ascii(
        event
            .resource_type
            .as_deref()
            .unwrap_or_else(|| event.principal.entity_type()),
        64,
    );
    let subject_id = truncate_ascii(
        &event
            .resource
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| event.principal.to_string()),
        255,
    );
    let actor = Actor::new(event.principal.entity_type(), event.principal.id())
        .unwrap_or_else(|_| Actor::system());
    Ok(PreparedLine {
        kind: AUDIT_KIND_AUTHZ_DECISION,
        subject,
        subject_id,
        tenant_id: event.tenant.clone().unwrap_or_default(),
        action: action.to_owned(),
        changes,
        actor,
    })
}

pub(super) fn prepare_change(event: &AuthzChangeEvent) -> Result<PreparedLine, AuthzError> {
    let changes = serde_json::to_value(event)
        .map_err(|err| AuthzError::Internal(format!("serialize authz_change: {err}")))?;
    let action = serde_json::to_value(event.change_kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{:?}", event.change_kind));
    let subject = truncate_ascii(event.target.entity_type(), 64);
    let subject_id = truncate_ascii(&event.target.to_string(), 255);
    let actor = match event.actor_id.as_deref() {
        Some(id) => Actor::new(event.actor_type.as_str(), id).unwrap_or_else(|_| Actor::system()),
        None => Actor::system(),
    };
    Ok(PreparedLine {
        kind: AUDIT_KIND_AUTHZ_CHANGE,
        subject,
        subject_id,
        tenant_id: String::new(),
        action: truncate_ascii(&action, 32),
        changes,
        actor,
    })
}

pub(super) async fn write_batch_to_store(
    store: &dyn AuditLogStore,
    batch: &[PreparedLine],
) -> Result<(), AuthzError> {
    if batch.is_empty() {
        return Ok(());
    }
    let lines: Vec<LogLine<'_>> = batch.iter().map(PreparedLine::as_line).collect();
    store
        .write_batch(&lines)
        .await
        .map_err(|err| AuthzError::Unavailable(format!("batch insert authz audit failed: {err}")))
}

pub(super) async fn write_decision_to_store(
    store: &dyn AuditLogStore,
    event: &AuthzDecisionEvent,
) -> Result<(), AuthzError> {
    let prepared = prepare_decision(event)?;
    store
        .write(prepared.as_line())
        .await
        .map_err(|err| AuthzError::Unavailable(format!("insert authz_decision failed: {err}")))
}

pub(super) async fn write_change_to_store(
    store: &dyn AuditLogStore,
    event: &AuthzChangeEvent,
) -> Result<(), AuthzError> {
    let prepared = prepare_change(event)?;
    store
        .write(prepared.as_line())
        .await
        .map_err(|err| AuthzError::Unavailable(format!("insert authz_change failed: {err}")))
}

fn truncate_ascii(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}
