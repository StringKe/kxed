use super::TaskStoreError;
use kxed_core::audit::{now_expr, Actor, ActorIdKind, ActorIdValue, SqlDialect, Stamp};
use sea_orm::sea_query::{Expr, ExprTrait, InsertStatement, Query, SelectStatement, UnionType};
use sea_orm::QueryResult;
use std::sync::Arc;

const CLOCK: &str = "kxed_clock";
const AT: &str = "at";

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
                SqlDialect::MySql | SqlDialect::Sqlite => Expr::val(id.as_bytes().to_vec()),
            },
        }
    }

    /// `*_by_id` 与 `*_by_type` 的写入值。
    pub fn by(self, stamp: &Stamp) -> [Expr; 2] {
        [self.id(&stamp.id), Expr::val(stamp.actor_type.to_string())]
    }

    /// 多行 INSERT，`columns` 之后接 `CREATED`；每行的 created_* 与 updated_* 共用同一个时刻与写入者。
    /// SQLite 的时刻是逐次求值的字符串格式化，改写成 INSERT ... SELECT 后每行只求值一次；
    /// PostgreSQL 与 MySQL 的时刻函数是语句内常量，保留 VALUES，不为每行多出一个查询块。
    pub fn insert(
        self,
        table: &'static str,
        columns: &[&'static str],
        rows: impl IntoIterator<Item = (Vec<Expr>, [Expr; 2])>,
    ) -> Result<InsertStatement, TaskStoreError> {
        let mut statement = Query::insert()
            .into_table(table)
            .columns(columns.iter().copied().chain(CREATED))
            .to_owned();
        if !matches!(self.dialect, SqlDialect::Sqlite) {
            for (values, [id, kind]) in rows {
                let at = self.now();
                let audit = [at.clone(), id.clone(), kind.clone(), at, id, kind];
                statement
                    .values(values.into_iter().chain(audit))
                    .map_err(|_| TaskStoreError::InvalidRecord)?;
            }
            return Ok(statement);
        }
        let at = Expr::col((CLOCK, AT));
        let mut source: Option<SelectStatement> = None;
        for (values, [id, kind]) in rows {
            let audit = [at.clone(), id.clone(), kind.clone(), at.clone(), id, kind];
            let clock = Query::select().expr_as(self.now(), AT).to_owned();
            // 后接 ON CONFLICT 时末尾的 FROM 必须带 WHERE，否则 SQLite 把 ON 解析成连接条件。
            let arm = Query::select()
                .exprs(values.into_iter().chain(audit))
                .from_subquery(clock, CLOCK)
                .and_where(Expr::cust("TRUE"))
                .to_owned();
            match source.as_mut() {
                Some(source) => {
                    source.union(UnionType::All, arm);
                }
                None => source = Some(arm),
            }
        }
        statement
            .select_from(source.ok_or(TaskStoreError::InvalidRecord)?)
            .map_err(|_| TaskStoreError::InvalidRecord)?;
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

    /// 迁移回填的存量行 created_by_type 为空串，还原为 system。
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
            (ActorIdKind::Uuid, SqlDialect::MySql | SqlDialect::Sqlite) => {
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
