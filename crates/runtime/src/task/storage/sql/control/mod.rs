//! 共享控制表 `kxed_task_control`：队列暂停、并发覆盖、维护状态、互斥键与全局并发占用、限速窗口和唯一键，各进程经它看到同一份状态。

pub(super) mod exclusive;
#[cfg(all(test, feature = "task-sqlite"))]
mod exclusive_tests;
pub(super) mod limits;
pub(super) mod schema;
pub(super) mod unique;

use super::{SqlTaskStore, TaskStoreError};
use crate::task::storage::{expiry_ms, ControlKind, ControlRow};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, OnConflict, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

const COLUMNS: [&str; 6] = [
    "namespace",
    "kind",
    "name",
    "state",
    "until_unix_ms",
    "payload",
];
const KEY: [&str; 3] = ["namespace", "kind", "name"];

impl SqlTaskStore {
    pub(super) fn build_control_insert_ignore(
        &self,
        values: [Expr; 6],
    ) -> Result<sea_orm::sea_query::InsertStatement, TaskStoreError> {
        Ok(Query::insert()
            .into_table(self.control_table())
            .columns(COLUMNS)
            .values(values)
            .map_err(|_| TaskStoreError::InvalidRecord)?
            .on_conflict(OnConflict::new().do_nothing_on(KEY).to_owned())
            .to_owned())
    }

    pub(super) async fn insert_control_ignore(
        &self,
        values: [Expr; 6],
    ) -> Result<(), TaskStoreError> {
        let insert = self.build_control_insert_ignore(values)?;
        self.execute_write(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(())
    }

    fn control_row(&self, kind: i64, name: &str) -> Cond {
        Cond::all()
            .add(Expr::col("namespace").eq(self.namespace.clone()))
            .add(Expr::col("kind").eq(kind))
            .add(Expr::col("name").eq(name.to_owned()))
    }

    /// 按数据库时钟在同一条查询中过滤未到期控制行；未知的 `kind` 编码在解码时跳过。
    pub(super) async fn read_control(&self) -> Result<Vec<ControlRow>, TaskStoreError> {
        let live = Cond::any()
            .add(Expr::col("until_unix_ms").eq(0_i64))
            .add(Expr::col("until_unix_ms").gt(self.now()));
        let public_kind = Cond::any()
            .add(Expr::col("kind").lt(exclusive::EXCLUSIVE))
            .add(Expr::col("kind").eq(ControlKind::PeerSeed.code()))
            .add(Expr::col("kind").eq(ControlKind::CronPause.code()));
        let query = Query::select()
            .columns(["kind", "name", "state", "until_unix_ms", "payload"])
            .from(self.control_table())
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .cond_where(public_kind)
            .cond_where(live)
            .to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let mut control = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(kind) = ControlKind::from_code(row.try_get("", "kind").map_err(corrupt)?)
            else {
                continue;
            };
            control.push(ControlRow {
                kind,
                name: row.try_get("", "name").map_err(corrupt)?,
                state: row.try_get("", "state").map_err(corrupt)?,
                until_unix_ms: row.try_get("", "until_unix_ms").map_err(corrupt)?,
                payload: row.try_get("", "payload").map_err(corrupt)?,
            });
        }
        Ok(control)
    }

    /// 先保证行存在再覆盖：两条语句各自幂等，并发写入时以最后执行的覆盖为准。
    pub(super) async fn write_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), TaskStoreError> {
        row.validate()?;
        let millis = expiry_ms(expires_in)?;
        let until = || match millis {
            0 => Expr::val(0_i64),
            millis => self.now().add(millis),
        };
        let kind = row.kind.code();
        let values: [Expr; 6] = [
            self.namespace.clone().into(),
            kind.into(),
            row.name.clone().into(),
            row.state.into(),
            until(),
            row.payload.clone().into(),
        ];
        self.insert_control_ignore(values).await?;
        let update = Query::update()
            .table(self.control_table())
            .value("state", row.state)
            .value("until_unix_ms", until())
            .value("payload", row.payload)
            .cond_where(self.control_row(kind, &row.name))
            .to_owned();
        self.execute_write(&update)
            .await
            .map(drop)
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    pub(super) async fn remove_control(
        &self,
        kind: ControlKind,
        name: String,
    ) -> Result<(), TaskStoreError> {
        let delete = Query::delete()
            .from_table(self.control_table())
            .cond_where(self.control_row(kind.code(), &name))
            .to_owned();
        self.execute_write(&delete)
            .await
            .map(drop)
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    /// 随终态记录回收一并删除已到期的控制行与互斥占用；仅在当轮终态清理无积压时按 `unique_page` 分页清理唯一键行。
    pub(super) async fn prune_control(&self, unique_page: Option<usize>) {
        self.table_state.exclusive.forget_expired();
        let delete = Query::delete()
            .from_table(self.control_table())
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("until_unix_ms").gt(0_i64))
            .and_where(Expr::col("until_unix_ms").lte(self.now()))
            .to_owned();
        if let Err(error) = self.execute_write(&delete).await {
            let _ = self.acquire_or_unavailable(error);
        }
        if let Some(limit) = unique_page {
            self.prune_unique(limit).await;
        }
    }
}
