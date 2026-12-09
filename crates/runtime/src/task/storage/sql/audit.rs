use super::TaskStoreError;
use kxed_core::audit::{now_expr, Actor, ActorIdKind, ActorIdValue, SqlDialect, Stamp};
use sea_orm::sea_query::{Expr, ExprTrait, InsertStatement, IntoTableRef, Query};
use sea_orm::QueryResult;
use std::sync::Arc;

/// INSERT 同时写入的 created_* 与 updated_* 列，顺序与 `Audit::created` 的值一致。
const CREATED: [&str; 6] = [
    "created_at",
    "created_by_id",
    "created_by_type",
    "updated_at",
    "updated_by_id",
    "updated_by_type",
];

pub(super) const CREATOR: [&str; 2] = ["created_by_id", "created_by_type"];

/// 审计列的方言与全应用统一的 actor id 类型。
#[derive(Clone, Copy)]
pub(super) struct Audit {
    pub dialect: SqlDialect,
    pub kind: ActorIdKind,
}

#[derive(Clone, Copy)]
pub(super) enum UpdatedBy<'a> {
    /// 执行者代表提交者推进记录，updated_by_* 复制本行的 created_by_*。
    Creator,
    Actor(&'a Stamp),
}

impl Audit {
    pub fn now(self) -> Expr {
        Expr::cust(now_expr(self.dialect))
    }

    /// subject 无法无损转为配置的 id 类型时拒绝写入，不写零值。
    pub fn stamp(self, actor: &Actor) -> Result<Stamp, TaskStoreError> {
        actor
            .stamp(self.kind)
            .map_err(|_| TaskStoreError::InvalidRecord)
    }

    /// uuid 的编码与 SeaORM 对同一类型的编码一致：PostgreSQL 原生 uuid，其余后端 16 字节。
    fn id(self, value: &ActorIdValue) -> Expr {
        match value {
            ActorIdValue::Int(id) => Expr::val(*id),
            ActorIdValue::Text(id) => Expr::val(id.to_string()),
            ActorIdValue::Uuid(id) => match self.dialect {
                SqlDialect::Postgres => Expr::val(id.to_string()).cast_as("uuid"),
                SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Sqlite => {
                    Expr::val(id.as_bytes().to_vec())
                }
            },
        }
    }

    /// `*_by_id` 与 `*_by_type` 的写入值。
    pub fn by(self, stamp: &Stamp) -> [Expr; 2] {
        [self.id(&stamp.id), Expr::val(stamp.actor_type.to_string())]
    }

    /// 构造多行 `INSERT` 并在业务列后追加 `CREATED` 审计列，每行的创建与更新列共享同一数据库时刻与操作者（使用 `VALUES` 避免 SQLite 为逐行子查询增加编译开销）。
    pub fn insert(
        self,
        table: impl IntoTableRef,
        columns: &[&'static str],
        rows: impl IntoIterator<Item = (Vec<Expr>, [Expr; 2])>,
    ) -> Result<InsertStatement, TaskStoreError> {
        let mut statement = Query::insert()
            .into_table(table)
            .columns(columns.iter().copied().chain(CREATED))
            .to_owned();
        for (values, [id, kind]) in rows {
            let at = self.now();
            let audit = [at.clone(), id.clone(), kind.clone(), at, id, kind];
            statement
                .values(values.into_iter().chain(audit))
                .map_err(|_| TaskStoreError::InvalidRecord)?;
        }
        Ok(statement)
    }

    pub fn updated(self, by: UpdatedBy<'_>) -> [(&'static str, Expr); 3] {
        let (id, kind) = match by {
            UpdatedBy::Creator => (Expr::col("created_by_id"), Expr::col("created_by_type")),
            UpdatedBy::Actor(stamp) => {
                (self.id(&stamp.id), Expr::val(stamp.actor_type.to_string()))
            }
        };
        [
            ("updated_at", self.now()),
            ("updated_by_id", id),
            ("updated_by_type", kind),
        ]
    }

    pub fn deleted(self, by: &Stamp) -> [(&'static str, Expr); 3] {
        [
            ("deleted_at", self.now()),
            ("deleted_by_id", self.id(&by.id)),
            ("deleted_by_type", Expr::val(by.actor_type.to_string())),
        ]
    }

    /// 字面 NULL 不带参数类型，PostgreSQL 才能赋给 uuid 与时间列。
    pub fn restored(self) -> [(&'static str, Expr); 3] {
        ["deleted_at", "deleted_by_id", "deleted_by_type"]
            .map(|column| (column, Expr::cust("NULL")))
    }

    /// `created_by_type` 为空串时按 `system` 还原。
    pub fn creator(self, row: &QueryResult) -> Result<Actor, TaskStoreError> {
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let actor_type = row
            .try_get::<String>("", "created_by_type")
            .map_err(corrupt)?;
        let id = match (self.kind, self.dialect) {
            (ActorIdKind::BigInt, _) => {
                ActorIdValue::Int(row.try_get("", "created_by_id").map_err(corrupt)?)
            }
            (ActorIdKind::Uuid, SqlDialect::Postgres) => {
                ActorIdValue::Uuid(row.try_get("", "created_by_id").map_err(corrupt)?)
            }
            (ActorIdKind::Uuid, SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Sqlite) => {
                let bytes = row
                    .try_get::<Vec<u8>>("", "created_by_id")
                    .map_err(corrupt)?;
                ActorIdValue::Uuid(
                    uuid::Uuid::from_slice(&bytes).map_err(|_| TaskStoreError::CorruptRecord)?,
                )
            }
            (ActorIdKind::Varchar(_), _) => ActorIdValue::Text(Arc::from(
                row.try_get::<String>("", "created_by_id")
                    .map_err(corrupt)?,
            )),
        };
        Actor::from_stored(&actor_type, &id).map_err(|_| TaskStoreError::CorruptRecord)
    }
}
