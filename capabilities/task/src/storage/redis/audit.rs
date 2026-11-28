use super::{RedisTaskStore, TaskStoreError};
use kxed_core::audit::{Actor, ActorIdKind};

/// `[规范 id 或空串, actor_type]`。id 以字符串保存，cjson 往返会把大整数截成 14 位有效数字。
pub(super) type ActorPair = (String, String);

pub(super) fn pair(actor: &Actor, kind: ActorIdKind) -> Result<ActorPair, TaskStoreError> {
    let stamp = actor
        .stamp(kind)
        .map_err(|_| TaskStoreError::InvalidRecord)?;
    Ok((
        stamp.id.subject().unwrap_or_default(),
        stamp.actor_type.to_string(),
    ))
}

/// 未记录操作者字段时按 `system` 还原，与 SQL 默认空串语义一致。
pub(super) fn stored(pair: Option<&ActorPair>) -> Result<Actor, TaskStoreError> {
    let Some((id, actor_type)) = pair else {
        return Ok(Actor::system());
    };
    let actor = if id.is_empty() {
        Actor::anonymous(actor_type.as_str())
    } else {
        Actor::new(actor_type.as_str(), id.as_str())
    };
    actor.map_err(|_| TaskStoreError::CorruptRecord)
}

impl RedisTaskStore {
    pub(super) fn by(&self, actor: &Actor) -> Result<ActorPair, TaskStoreError> {
        pair(actor, self.inner.actor_id)
    }
}
