use super::{ActorIdKind, AuditError};
use crate::Identity;
use std::sync::Arc;

pub const MAX_ACTOR_TYPE_BYTES: usize = 32;
pub const MAX_ACTOR_ID_BYTES: usize = 256;

/// 写入审计 `*_by_id` 与 `*_by_type` 的操作者。id 保存认证 subject 原文，写库时才按全应用统一的
/// `ActorIdKind` 转换，避免同一操作者在不同表里出现两种编码。
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Actor {
    actor_type: Arc<str>,
    id: Option<Arc<str>>,
}

/// 按 `ActorIdKind` 转换后的 id 列值；0、nil uuid 与空串表示没有登录用户。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActorIdValue {
    Int(i64),
    Uuid(uuid::Uuid),
    Text(Arc<str>),
}

impl ActorIdValue {
    /// 还原成认证 subject 原文；零值（无登录用户）为 `None`。Uuid 用 hyphenated 格式。
    pub fn subject(&self) -> Option<String> {
        match self {
            Self::Int(0) => None,
            Self::Int(id) => Some(id.to_string()),
            Self::Uuid(id) if id.is_nil() => None,
            Self::Uuid(id) => Some(id.hyphenated().to_string()),
            Self::Text(text) if text.is_empty() => None,
            Self::Text(text) => Some(text.to_string()),
        }
    }
}

impl Actor {
    pub fn new(
        actor_type: impl Into<Arc<str>>,
        id: impl Into<Arc<str>>,
    ) -> Result<Self, AuditError> {
        let id = id.into();
        if id.is_empty() || id.len() > MAX_ACTOR_ID_BYTES {
            return Err(AuditError::InvalidActorId);
        }
        Ok(Self {
            actor_type: actor_type_name(actor_type.into())?,
            id: Some(id),
        })
    }

    /// 调用方声明的操作者类型，没有具体用户，id 列写零值。
    pub fn anonymous(actor_type: impl Into<Arc<str>>) -> Result<Self, AuditError> {
        Ok(Self {
            actor_type: actor_type_name(actor_type.into())?,
            id: None,
        })
    }

    pub fn from_identity(identity: &Identity) -> Self {
        Self {
            actor_type: Arc::from(identity.guard().as_str()),
            id: Some(Arc::from(identity.subject())),
        }
    }

    /// 从审计列的 `*_by_type`/`*_by_id` 还原操作者。空 type 是迁移回填或未知来源，还原为 `system`；
    /// id 为零值还原为该 type 下的匿名操作者，不假造一个不存在的 subject。
    pub fn from_stored(actor_type: &str, id: &ActorIdValue) -> Result<Self, AuditError> {
        if actor_type.is_empty() {
            return Ok(Self::system());
        }
        match id.subject() {
            None => Self::anonymous(actor_type),
            Some(subject) => Self::new(actor_type, subject),
        }
    }

    pub fn system() -> Self {
        Self::internal("system")
    }

    pub fn cron() -> Self {
        Self::internal("cron")
    }

    pub fn scheduler() -> Self {
        Self::internal("scheduler")
    }

    pub fn janitor() -> Self {
        Self::internal("janitor")
    }

    pub fn event() -> Self {
        Self::internal("event")
    }

    pub fn resident() -> Self {
        Self::internal("resident")
    }

    fn internal(name: &'static str) -> Self {
        Self {
            actor_type: Arc::from(name),
            id: None,
        }
    }

    pub fn actor_type(&self) -> &str {
        &self.actor_type
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// 转成审计 id 列的值。subject 无法无损表示为该类型时报错，不静默写零值。
    pub fn id_value(&self, kind: ActorIdKind) -> Result<ActorIdValue, AuditError> {
        let Some(id) = self.id.as_deref() else {
            return Ok(kind.zero());
        };
        kind.parse(id)
    }

    pub fn stamp(&self, kind: ActorIdKind) -> Result<Stamp, AuditError> {
        Ok(Stamp {
            actor_type: self.actor_type.clone(),
            id: self.id_value(kind)?,
        })
    }

    pub fn is_system(&self) -> bool {
        self.id.is_none() && &*self.actor_type == "system"
    }
}

/// 已按 actor id 类型转换、可直接写入 `*_by_id` 与 `*_by_type` 的操作者。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub actor_type: Arc<str>,
    pub id: ActorIdValue,
}

impl std::fmt::Debug for Actor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Actor")
            .field("actor_type", &self.actor_type)
            .field("id", &self.id)
            .finish()
    }
}

fn actor_type_name(name: Arc<str>) -> Result<Arc<str>, AuditError> {
    let bytes = name.as_bytes();
    let valid = (1..=MAX_ACTOR_TYPE_BYTES).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|&byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    if valid {
        Ok(name)
    } else {
        Err(AuditError::InvalidActorType)
    }
}

impl ActorIdKind {
    pub fn zero(self) -> ActorIdValue {
        match self {
            Self::BigInt => ActorIdValue::Int(0),
            Self::Uuid => ActorIdValue::Uuid(uuid::Uuid::nil()),
            Self::Varchar(_) => ActorIdValue::Text(Arc::from("")),
        }
    }

    /// 只接受规范写法，并拒绝与零值相同的 subject，保证一个 id 值只对应一个 subject。
    pub fn parse(self, subject: &str) -> Result<ActorIdValue, AuditError> {
        match self {
            Self::BigInt => match subject.parse::<i64>() {
                Ok(id) if id > 0 && id.to_string() == subject => Ok(ActorIdValue::Int(id)),
                _ => Err(AuditError::ActorIdMismatch(self)),
            },
            Self::Uuid => match uuid::Uuid::try_parse(subject) {
                Ok(id) if !id.is_nil() && id.hyphenated().to_string() == subject => {
                    Ok(ActorIdValue::Uuid(id))
                }
                _ => Err(AuditError::ActorIdMismatch(self)),
            },
            Self::Varchar(length) => {
                if subject.is_empty() || subject.len() > usize::from(length) {
                    Err(AuditError::ActorIdMismatch(self))
                } else {
                    Ok(ActorIdValue::Text(Arc::from(subject)))
                }
            }
        }
    }
}
