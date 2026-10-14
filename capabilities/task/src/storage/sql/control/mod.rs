//! 共享控制表 `kxed_task_control`：队列暂停、并发覆盖、维护状态、互斥键与全局并发占用、限速窗口和唯一键，各进程经它看到同一份状态。

pub(super) mod exclusive;
#[cfg(all(test, feature = "storage-sqlite"))]
mod exclusive_tests;
pub(super) mod limits;
pub(super) mod schema;
pub(super) mod unique;

use super::{SqlTaskStore, TaskStoreError};
use crate::storage::{expiry_millis, ControlKind, ControlRow};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, OnConflict, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

pub(super) const CONTROL: &str = "kxed_task_control";
const COLUMNS: [&str; 6] = [
    "namespace",
    "kind",
    "name",
    "state",
    "until_unix_millis",
    "payload",
];
const KEY: [&str; 3] = ["namespace", "kind", "name"];

impl SqlTaskStore {
    fn control_row(&self, kind: i64, name: &str) -> Cond {
        Cond::all()
            .add(Expr::col("namespace").eq(self.namespace.clone()))
            .add(Expr::col("kind").eq(kind))
            .add(Expr::col("name").eq(name.to_owned()))
    }

    /// 到期判断与读取在同一条语句里按数据库时钟完成；本版本不认识的 kind 留给写入它的版本。
    pub(super) async fn read_control(&self) -> Result<Vec<ControlRow>, TaskStoreError> {
        let live = Cond::any()
            .add(Expr::col("until_unix_millis").eq(0_i64))
            .add(Expr::col("until_unix_millis").gt(self.now()));
        let query = Query::select()
            .columns(["kind", "name", "state", "until_unix_millis", "payload"])
            .from(CONTROL)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").lt(exclusive::EXCLUSIVE))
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
                until_unix_millis: row.try_get("", "until_unix_millis").map_err(corrupt)?,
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
        let millis = expiry_millis(expires_in)?;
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
        let insert = Query::insert()
            .into_table(CONTROL)
            .columns(COLUMNS)
            .values(values)
            .map_err(|_| TaskStoreError::InvalidRecord)?
            .on_conflict(OnConflict::new().do_nothing_on(KEY).to_owned())
            .to_owned();
        self.execute_write(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let update = Query::update()
            .table(CONTROL)
            .value("state", row.state)
            .value("until_unix_millis", until())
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
            .from_table(CONTROL)
            .cond_where(self.control_row(kind.code(), &name))
            .to_owned();
        self.execute_write(&delete)
            .await
            .map(drop)
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    /// 到期的暂停行与没有交还的互斥占用不再被任何读取采信，随终态记录的清理一并删除；失败留给下一轮。
    /// 终态记录还有积压的一轮不看唯一键，积压清完后每轮至多看 `unique_page` 行唯一键。
    pub(super) async fn prune_control(&self, unique_page: Option<usize>) {
        self.exclusive.forget_expired();
        let delete = Query::delete()
            .from_table(CONTROL)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("until_unix_millis").gt(0_i64))
            .and_where(Expr::col("until_unix_millis").lte(self.now()))
            .to_owned();
        if let Err(error) = self.execute_write(&delete).await {
            let _ = self.acquire_or_unavailable(error);
        }
        if let Some(limit) = unique_page {
            self.prune_unique(limit).await;
        }
    }
}
