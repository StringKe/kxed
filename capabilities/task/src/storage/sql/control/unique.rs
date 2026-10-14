//! 唯一键：控制表里 `(namespace, UNIQUE, 摘要)` 一行，`payload` 是最近接纳的持有者 TaskId，不随时间到期。
//! 挡不挡新提交只看持有者记录此刻的状态，所以结算、取消与清理都不用回头改这一行；持有者不再挡住时由下一次接纳接管。

use super::{COLUMNS, CONTROL, KEY};
use crate::storage::sql::outbox::On;
use crate::storage::sql::{SqlTaskStore, FORMAT, TABLE};
use crate::storage::{TaskStoreError, UniqueKey};
use crate::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{ConnectionTrait, DbErr};
use std::sync::{Arc, Mutex, PoisonError};

pub(in crate::storage::sql) const UNIQUE: i64 = 5;
/// 并发接纳轮流接管同一行时的重读上限；每一轮要么读到挡住的持有者，要么由本次接纳接管。
const ATTEMPTS: usize = 4;

impl SqlTaskStore {
    /// 同键持有者仍挡住新提交时返回它的 id，调用方不再写入；否则这一行改由 `id` 持有，调用方在同一连接上接着写入记录。
    pub(in crate::storage::sql) async fn take_unique<C: ConnectionTrait>(
        &self,
        connection: &C,
        unique: &UniqueKey,
        id: TaskId,
        on: On,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        let failed = |error: DbErr| on.failed(error, |error| self.acquire_or_unavailable(error));
        let name = const_hex::encode(unique.digest);
        let row = self.control_row(UNIQUE, &name);
        let own = id.to_string();
        for _ in 0..ATTEMPTS {
            let values: [Expr; 6] = [
                self.namespace.clone().into(),
                UNIQUE.into(),
                name.clone().into(),
                0_i64.into(),
                0_i64.into(),
                own.clone().into(),
            ];
            let insert = Query::insert()
                .into_table(CONTROL)
                .columns(COLUMNS)
                .values(values)
                .map_err(|_| TaskStoreError::InvalidRecord)?
                .on_conflict(OnConflict::new().do_nothing_on(KEY).to_owned())
                .to_owned();
            connection.execute(&insert).await.map_err(failed)?;
            let read = Query::select()
                .column("payload")
                .from(CONTROL)
                .cond_where(row.clone())
                .to_owned();
            let Some(found) = connection.query_one(&read).await.map_err(failed)? else {
                continue;
            };
            let holder: String = found
                .try_get("", "payload")
                .map_err(|_| TaskStoreError::CorruptRecord)?;
            if holder == own {
                return Ok(None);
            }
            let blocking = Query::select()
                .expr(Expr::val(1_i64))
                .from(TABLE)
                .cond_where(self.scope())
                .and_where(Expr::col("id").eq(holder.clone()))
                .and_where(Expr::col("format_version").eq(FORMAT))
                .and_where(Expr::col("state").lte(i64::from(unique.last_blocking_code())))
                .to_owned();
            if connection
                .query_one(&blocking)
                .await
                .map_err(failed)?
                .is_some()
            {
                return holder
                    .parse()
                    .map(Some)
                    .map_err(|_| TaskStoreError::CorruptRecord);
            }
            let take = Query::update()
                .table(CONTROL)
                .value("payload", own.clone())
                .cond_where(row.clone())
                .and_where(Expr::col("payload").eq(holder))
                .to_owned();
            connection.execute(&take).await.map_err(failed)?;
        }
        Err(TaskStoreError::Unavailable)
    }

    /// 持有者已结束或已清理的唯一键行不再挡任何提交，随控制行清理一并删除；失败留给下一轮。
    /// 每轮沿主键顺序只看 `limit` 行，几十万个唯一键也不在一轮里整表扫描，翻到末尾后从头再来。
    pub(in crate::storage::sql) async fn prune_unique(&self, limit: usize) {
        if let Err(error) = self.prune_unique_page(limit).await {
            let _ = self.acquire_or_unavailable(error);
        }
    }

    async fn prune_unique_page(&self, limit: usize) -> Result<(), DbErr> {
        let after = self.unique_cursor.get();
        let mut page = Query::select()
            .column("name")
            .from(CONTROL)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").eq(UNIQUE))
            .order_by("name", Order::Asc)
            .to_owned();
        if let Some(after) = after {
            page.and_where(Expr::col("name").gt(after));
        }
        let names: Vec<String> = self
            .database
            .query_all_raw(self.limited(&page, limit as u64))
            .await?
            .into_iter()
            .filter_map(|row| row.try_get::<String>("", "name").ok())
            .collect();
        self.unique_cursor
            .set(names.last().filter(|_| names.len() >= limit).cloned());
        if names.is_empty() {
            return Ok(());
        }
        let live = Query::select()
            .expr(Expr::val(1_i64))
            .from(TABLE)
            .and_where(Expr::col((TABLE, "namespace")).equals((CONTROL, "namespace")))
            .and_where(Expr::col((TABLE, "id")).equals((CONTROL, "payload")))
            .and_where(Expr::col((TABLE, "state")).lte(5_i64))
            .to_owned();
        let delete = Query::delete()
            .from_table(CONTROL)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").eq(UNIQUE))
            .and_where(Expr::col("name").is_in(names))
            .and_where(Expr::exists(live).not())
            .to_owned();
        self.execute_write(&delete).await.map(drop)
    }
}

/// 唯一键清理的翻页位置，clone 出的 store 共用同一个。
#[derive(Clone, Default)]
pub(in crate::storage::sql) struct PruneCursor(Arc<Mutex<Option<String>>>);

impl PruneCursor {
    fn get(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, after: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = after;
    }
}
