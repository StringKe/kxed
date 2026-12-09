//! `kxed_audit_log` 的行实体，建表见同目录 `table.rs`。

use crate::seaorm::audit::DateTimeUtc;
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "kxed_audit_log")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub tenant_id: String,
    pub action: String,
    #[sea_orm(column_type = "Text")]
    pub changes: String,
    pub actor_type: String,
    pub actor_id: String,
    pub created_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
