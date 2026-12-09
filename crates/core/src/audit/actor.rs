use super::{ActorIdKind, AuditError};
use crate::auth::{AuthContext, PrincipalUid};
use crate::Identity;
use std::sync::{Arc, LazyLock};

/// 内部操作者在每次 event、resident 与调度调用时构造，共享一份静态 `Arc<str>` 免去逐次分配。
macro_rules! internal_actors {
    ($($name:ident),* $(,)?) => {$(
        pub fn $name() -> Self {
            static ACTOR_TYPE: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(stringify!($name)));
            Self {
                actor_type: Arc::clone(&ACTOR_TYPE),
                id: None,
                impersonator: None,
                on_behalf_of: None,
                credential_id: None,
            }
        }
    )*};
}

pub const MAX_ACTOR_TYPE_BYTES: usize = 64;
pub const MAX_ACTOR_ID_BYTES: usize = 256;

/// 写入审计 `*_by_id` 与 `*_by_type` 的操作者，统一为 Cedar `(entity_type, entity_id)` 并携带可选双主体链
/// （`impersonator` 模拟操作者、`on_behalf_of` 服务委托发起人）与 `credential_id`。
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Actor {
    actor_type: Arc<str>,
    id: Option<Arc<str>>,
    impersonator: Option<Box<PrincipalUid>>,
    on_behalf_of: Option<Box<PrincipalUid>>,
    credential_id: Option<Arc<str>>,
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
        entity_type: impl Into<Arc<str>>,
        entity_id: impl Into<Arc<str>>,
    ) -> Result<Self, AuditError> {
        let id = entity_id.into();
        if id.is_empty() || id.len() > MAX_ACTOR_ID_BYTES {
            return Err(AuditError::InvalidActorId);
        }
        Ok(Self {
            actor_type: actor_type_name(entity_type.into())?,
            id: Some(id),
            impersonator: None,
            on_behalf_of: None,
            credential_id: None,
        })
    }

    /// 调用方声明的操作者类型，没有具体实体 ID，id 列写零值。
    pub fn anonymous(entity_type: impl Into<Arc<str>>) -> Result<Self, AuditError> {
        Ok(Self {
            actor_type: actor_type_name(entity_type.into())?,
            id: None,
            impersonator: None,
            on_behalf_of: None,
            credential_id: None,
        })
    }

    /// 从 Cedar [`PrincipalUid`] 构造操作者。
    pub fn from_principal(principal: &PrincipalUid) -> Result<Self, AuditError> {
        Self::new(
            Arc::clone(principal.entity_type_arc()),
            Arc::clone(principal.id_arc()),
        )
    }

    /// 从 Cedar [`PrincipalUid`] 与 [`AuthContext`] 构造完整双主体操作者（保留 `impersonator`、`on_behalf_of` 与 `credential_id`）。
    pub fn from_principal_with_context(
        principal: &PrincipalUid,
        context: &AuthContext,
    ) -> Result<Self, AuditError> {
        let mut actor = Self::from_principal(principal)?;
        if let Some(impersonator) = &context.impersonator {
            actor.impersonator = Some(Box::new(impersonator.clone()));
        }
        if let Some(on_behalf_of) = &context.on_behalf_of {
            actor.on_behalf_of = Some(Box::new(on_behalf_of.clone()));
        }
        if let Some(credential_id) = &context.credential_id {
            actor.credential_id = Some(Arc::from(credential_id.as_str()));
        }
        Ok(actor)
    }

    /// 从现有 [`Identity`] 构造双主体操作者：主 `(entity_type, entity_id)` 保留当前主体，模拟登录时同时记录 `impersonator` 而不丢弃被模拟者。
    pub fn from_identity(identity: &Identity) -> Self {
        let impersonator = identity.impersonator().map(|imp| {
            Box::new(PrincipalUid {
                entity_type: Arc::clone(imp.guard().as_arc()),
                id: Arc::clone(imp.subject_arc()),
            })
        });
        Self {
            actor_type: Arc::clone(identity.guard().as_arc()),
            id: Some(Arc::clone(identity.subject_arc())),
            impersonator,
            on_behalf_of: None,
            credential_id: identity.credential_id().map(Arc::from),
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

    internal_actors!(system, cron, scheduler, janitor, event, resident);

    #[must_use]
    pub fn with_impersonator(mut self, impersonator: PrincipalUid) -> Self {
        self.impersonator = Some(Box::new(impersonator));
        self
    }

    #[must_use]
    pub fn with_on_behalf_of(mut self, on_behalf_of: PrincipalUid) -> Self {
        self.on_behalf_of = Some(Box::new(on_behalf_of));
        self
    }

    #[must_use]
    pub fn with_credential_id(mut self, credential_id: impl Into<Arc<str>>) -> Self {
        self.credential_id = Some(credential_id.into());
        self
    }

    pub fn actor_type(&self) -> &str {
        &self.actor_type
    }

    pub fn entity_type(&self) -> &str {
        &self.actor_type
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn entity_id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn principal_uid(&self) -> Option<PrincipalUid> {
        self.id.as_ref().map(|id| PrincipalUid {
            entity_type: Arc::clone(&self.actor_type),
            id: Arc::clone(id),
        })
    }

    pub fn impersonator(&self) -> Option<&PrincipalUid> {
        self.impersonator.as_deref()
    }

    pub fn on_behalf_of(&self) -> Option<&PrincipalUid> {
        self.on_behalf_of.as_deref()
    }

    pub fn credential_id(&self) -> Option<&str> {
        self.credential_id.as_deref()
    }

    /// 审计 9 列落库时使用的有效操作者（存在 `impersonator` 时落真实操作者，同时完整双主体由审计日志保留）。
    pub fn effective_stamp(&self, kind: ActorIdKind) -> Result<Stamp, AuditError> {
        if let Some(impersonator) = self.impersonator.as_deref() {
            return Self::from_principal(impersonator)?.stamp(kind);
        }
        self.stamp(kind)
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
            .field("entity_type", &self.actor_type)
            .field("entity_id", &self.id)
            .field("impersonator", &self.impersonator)
            .field("on_behalf_of", &self.on_behalf_of)
            .field("credential_id", &self.credential_id)
            .finish()
    }
}

fn actor_type_name(name: Arc<str>) -> Result<Arc<str>, AuditError> {
    if name.len() <= MAX_ACTOR_TYPE_BYTES && crate::auth::is_valid_entity_type(&name) {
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
