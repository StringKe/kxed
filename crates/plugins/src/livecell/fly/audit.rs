use crate::livecell::Viewer;
use kxed_core::audit::{current_actor, Actor, ActorIdKind, ActorIdValue};
use kxed_livecell::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceError};

/// 把页面 viewer 换算成审计操作者。viewer 带 guard 与 subject 时以它为准（模拟登录时取真实操作者），匿名页面沿用当前调用链的操作者；换算失败时本次写入失败，不回落为 system。
#[derive(Clone, Copy, Debug)]
pub struct FlyRecordAudit {
    kind: ActorIdKind,
}

impl FlyRecordAudit {
    pub fn new(kind: ActorIdKind) -> Self {
        Self { kind }
    }
}

impl RecordAudit for FlyRecordAudit {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError> {
        let stamp = match (viewer.guard(), viewer.impersonator().or(viewer.subject())) {
            (Some(guard), Some(subject)) => Actor::new(guard, subject)
                .and_then(|actor| actor.stamp(self.kind))
                .map_err(|error| error.to_string()),
            (_, None) => current_actor()
                .stamp(self.kind)
                .map_err(|error| error.to_string()),
            (None, Some(_)) => Err("viewer subject has no guard".to_string()),
        };
        let stamp = stamp.map_err(|reason| {
            tracing::warn!(
                target: "kxed::livecell",
                %reason,
                "Fly record audit rejected the viewer"
            );
            ResourceError::failed("The acting user cannot be recorded")
        })?;
        let actor_id = match stamp.id {
            ActorIdValue::Int(id) => AuditActorId::Int(id),
            ActorIdValue::Uuid(id) => AuditActorId::Uuid(id.into_bytes()),
            ActorIdValue::Text(id) => AuditActorId::Text(id),
        };
        Ok(AuditStamp {
            actor_type: stamp.actor_type,
            actor_id,
        })
    }
}
