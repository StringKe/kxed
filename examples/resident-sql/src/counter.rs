//! 计数器实体：状态在 SQL 里，内存只是当前 owner 的缓存。归属迁移后新 owner 在 `activate` 里用更大的
//! fence 认领行，前任此后的写入因 fence 不符影响 0 行，调用 `supersede` 让出，不会覆盖新 owner 的计数。

use super::store;
use kxed::axum::http::StatusCode;
use kxed::plugins::seaorm::{DatabaseConnection, DbError};
use kxed::prelude::*;
use std::sync::Arc;

pub(crate) struct Counter {
    id: String,
    value: i64,
    db: Arc<DatabaseConnection>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Increment;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Get;

#[resident(
    namespace = "resident_sql.counter",
    max_call = 64,
    max_reply = 64,
    idle = "5m"
)]
impl Resident for Counter {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let db = ctx.app().require_state::<DatabaseConnection>()?;
        let id = ctx.id().as_str().to_owned();
        match store::claim(&db, &id, ctx.fence())
            .await
            .map_err(DbError::from)?
        {
            Some(value) => Ok(Counter { id, value, db }),
            // 认领失败时 handler 没有运行、没有写入，503 让 `?` 与 `CallRetry` 都按未执行重发到新 owner。
            None => {
                ctx.supersede();
                Err(AppErr::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("counter {id} is being claimed by a newer activation"),
                ))
            }
        }
    }
}

#[handles]
impl Handles<Get> for Counter {
    type Reply = i64;

    async fn handle(&mut self, _: Get, _ctx: &ResidentCtx) -> Result<i64, AppErr> {
        Ok(self.value)
    }
}

#[handles]
impl Handles<Increment> for Counter {
    type Reply = i64;

    async fn handle(&mut self, _: Increment, ctx: &ResidentCtx) -> Result<i64, AppErr> {
        let next = self.value + 1;
        // 写入出错时库里可能已经是 next，内存缓存不再可信，让出后由下一次激活从库里重读。
        match store::commit(&self.db, &self.id, ctx.fence(), next).await {
            Ok(true) => {
                self.value = next;
                Ok(next)
            }
            Ok(false) => {
                ctx.supersede();
                Err(superseded(&self.id))
            }
            Err(error) => {
                ctx.supersede();
                Err(DbError::from(error).into())
            }
        }
    }
}

fn superseded(id: &str) -> AppErr {
    AppErr::new(
        StatusCode::CONFLICT,
        format!("counter {id} is owned by a newer activation"),
    )
}
