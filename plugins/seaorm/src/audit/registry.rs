use super::{ActorIdKind, AuditIdType, AuditedEntity};
use kxed_core::plugin::{PluginError, PluginResult};

/// 实体声明的 id 类型族必须与 `audit.actor_id_type` 一致，否则审计列无法关联用户表。
pub(crate) fn check_entities(kind: ActorIdKind) -> PluginResult {
    let mut mismatched: Vec<String> = inventory::iter::<AuditedEntity>
        .into_iter()
        .filter(|entity| !entity.id.matches(kind))
        .map(|entity| format!("{} (id = {})", entity.table, declared(entity.id)))
        .collect();
    if mismatched.is_empty() {
        return Ok(());
    }
    mismatched.sort_unstable();
    mismatched.dedup();
    Err(PluginError::message(format!(
        "audited entities do not match audit.actor_id_type = {}: {}",
        configured(kind),
        mismatched.join(", ")
    )))
}

fn declared(id: AuditIdType) -> &'static str {
    match id {
        AuditIdType::BigInt => "i64",
        AuditIdType::Uuid => "Uuid",
        AuditIdType::Text => "String",
    }
}

fn configured(kind: ActorIdKind) -> &'static str {
    match kind {
        ActorIdKind::BigInt => "bigint",
        ActorIdKind::Uuid => "uuid",
        ActorIdKind::Varchar(_) => "varchar",
    }
}
