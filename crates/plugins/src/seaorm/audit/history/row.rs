//! 审计日志表的行模型与列标识（无硬编码表名，配合 [`super::AuditTables`] 动态定位表）。

use crate::seaorm::audit::DateTimeUtc;
use sea_orm::sea_query::Iden;
use sea_orm::FromQueryResult;

#[derive(Copy, Clone, Debug)]
pub(crate) enum Col {
    Id,
    Kind,
    Subject,
    SubjectId,
    TenantId,
    Action,
    Changes,
    ActorType,
    ActorId,
    CreatedAt,
}

impl Iden for Col {
    fn unquoted(&self) -> &str {
        match self {
            Self::Id => "id",
            Self::Kind => "kind",
            Self::Subject => "subject",
            Self::SubjectId => "subject_id",
            Self::TenantId => "tenant_id",
            Self::Action => "action",
            Self::Changes => "changes",
            Self::ActorType => "actor_type",
            Self::ActorId => "actor_id",
            Self::CreatedAt => "created_at",
        }
    }
}

impl Col {
    pub(crate) const ALL: [Self; 10] = [
        Self::Id,
        Self::Kind,
        Self::Subject,
        Self::SubjectId,
        Self::TenantId,
        Self::Action,
        Self::Changes,
        Self::ActorType,
        Self::ActorId,
        Self::CreatedAt,
    ];
}

#[derive(Clone, Debug, PartialEq, FromQueryResult)]
pub struct Model {
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub tenant_id: String,
    pub action: String,
    pub changes: String,
    pub actor_type: String,
    pub actor_id: String,
    pub created_at: DateTimeUtc,
}

#[cfg(test)]
pub struct Entity;

#[cfg(test)]
pub struct FindAll;

#[cfg(test)]
impl Entity {
    pub fn find() -> FindAll {
        FindAll
    }
}

#[cfg(test)]
impl FindAll {
    pub async fn all(
        self,
        db: &impl sea_orm::ConnectionTrait,
    ) -> Result<Vec<Model>, sea_orm::DbErr> {
        super::read::select_all_models(db, &super::AuditTables::default()).await
    }
}
