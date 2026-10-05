//! cookie session 放进共享 SQLite：请求落到任何进程都读到同一条 record，进程被 SIGKILL 后登录态仍在。

use crate::db::{self, Db};
use kxed::plugins::seaorm::sea_orm::sea_query::OnConflict;
use kxed::plugins::seaorm::sea_orm::sea_query::{Expr, Func, Query};
use kxed::plugins::seaorm::sea_orm::{
    ActiveValue::Set, ColumnTrait, DbErr, EntityTrait, ExprTrait, QueryFilter, QuerySelect,
    TryInsertResult,
};
use kxed::plugins::session::async_trait::async_trait;
use kxed::plugins::session::tower_sessions::session::Id;
use kxed::plugins::session::tower_sessions::session_store::{Error, Result};
use kxed::plugins::session::{LoadedRecord, SessionBackend, StoredRecord};

pub mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_sessions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub bytes: Vec<u8>,
        pub expires_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity};

/// 每次写入顺带删掉一小批过期行，不需要单独的清理任务，也不会一次锁住整张表。
const EXPIRED_SWEEP_BATCH: u64 = 64;

#[derive(Clone)]
pub struct SqliteSessions {
    db: Db,
}

impl std::fmt::Debug for SqliteSessions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SqliteSessions")
    }
}

impl SqliteSessions {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    async fn sweep(&self) -> Result<()> {
        let expired = Query::select()
            .column(Column::Id)
            .from(Entity)
            .and_where(Column::ExpiresAt.lte(db::now()))
            .limit(EXPIRED_SWEEP_BATCH)
            .to_owned();
        Entity::delete_many()
            .filter(Column::Id.in_subquery(expired))
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(backend)
    }
}

fn record(id: &Id, record: &StoredRecord) -> ActiveModel {
    ActiveModel {
        id: Set(id.to_string()),
        bytes: Set(record.bytes.clone()),
        expires_at: Set(record.expiry.unix_timestamp()),
    }
}

fn backend(error: DbErr) -> Error {
    kxed::tracing::warn!(%error, "session store query failed");
    Error::Backend("session store unavailable".to_owned())
}

#[async_trait]
impl SessionBackend for SqliteSessions {
    async fn create(&self, id: &Id, stored: &StoredRecord) -> Result<bool> {
        self.sweep().await?;
        let inserted = Entity::insert(record(id, stored))
            .on_conflict_do_nothing_on([Column::Id])
            .exec_without_returning(&self.db)
            .await
            .map_err(backend)?;
        Ok(matches!(inserted, TryInsertResult::Inserted(1)))
    }

    async fn save(&self, id: &Id, stored: &StoredRecord) -> Result<()> {
        let upsert = OnConflict::column(Column::Id)
            .update_columns([Column::Bytes, Column::ExpiresAt])
            .to_owned();
        Entity::insert(record(id, stored))
            .on_conflict(upsert)
            .exec_without_returning(&self.db)
            .await
            .map(drop)
            .map_err(backend)
    }

    /// 超限 record 只按长度判定，内容不出数据库。
    async fn load(&self, id: &Id, max_bytes: usize) -> Result<LoadedRecord> {
        let bounded = Expr::case(
            Func::cust("length")
                .arg(Expr::col(Column::Bytes))
                .lte(max_bytes as i64),
            Expr::col(Column::Bytes),
        )
        .finally(Expr::null());
        let row = Entity::find()
            .select_only()
            .expr_as(bounded, "bytes")
            .filter(Column::Id.eq(id.to_string()))
            .filter(Column::ExpiresAt.gt(db::now()))
            .into_tuple::<Option<Vec<u8>>>()
            .one(&self.db)
            .await
            .map_err(backend)?;
        Ok(match row {
            None => LoadedRecord::Missing,
            Some(None) => LoadedRecord::Oversized,
            Some(Some(bytes)) => LoadedRecord::Encoded(bytes),
        })
    }

    async fn delete(&self, id: &Id) -> Result<()> {
        Entity::delete_by_id(id.to_string())
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(backend)
    }
}
