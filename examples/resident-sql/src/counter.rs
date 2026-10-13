//! 计数器实体：状态在 SQL 里，内存只是当前 owner 的缓存。归属迁移后新 owner 在 `activate` 里用更大的
//! fence 认领行，前任此后的写入因 fence 不符影响 0 行，调用 `supersede` 让出，不会覆盖新 owner 的计数。

use super::store;
use kxed::plugins::seaorm::DatabaseConnection;
use kxed::prelude::*;
use std::sync::Arc;

pub(crate) struct Counter {
    id: String,
    value: i64,
    db: Arc<DatabaseConnection>,
    /// 写入在 `await` 途中被 `call_timeout` 取消时保持为 true：库里的值与缓存不再可信。
    unsettled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Increment;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Get;

// `max_reply` 同时限制编码后的 `AppErr`，带消息与 code 的业务错误超过 64 字节，超限会变成 502 `resident_reply_undeliverable`。
#[resident(max_call = 64, max_reply = 256, idle = "5m")]
impl Resident for Counter {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let db = ctx.db()?;
        let id = ctx.id().as_str().to_owned();
        match store::claim(&db, &id, ctx.fence()).await? {
            Some(value) => Ok(Counter {
                id,
                value,
                db,
                unsettled: false,
            }),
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

impl Counter {
    /// 被取消的写入可能还停在网络或冻结的库里，同一 fence 的下一次写入挡不住它落地；
    /// 让出后新激活用更大的 fence 认领并重读，迟到的旧写入因 fence 不符影响 0 行。
    fn settled(&self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        if !self.unsettled {
            return Ok(());
        }
        ctx.supersede();
        Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "counter {} is re-reading after an interrupted write",
                self.id
            ),
        )
        .with_code("counter_write_interrupted"))
    }
}

#[handles]
impl Handles<Get> for Counter {
    type Reply = i64;

    async fn handle(&mut self, _: Get, ctx: &ResidentCtx) -> Result<i64, AppErr> {
        self.settled(ctx)?;
        Ok(self.value)
    }
}

#[handles]
impl Handles<Increment> for Counter {
    type Reply = i64;

    async fn handle(&mut self, _: Increment, ctx: &ResidentCtx) -> Result<i64, AppErr> {
        self.settled(ctx)?;
        let next = self.value + 1;
        self.unsettled = true;
        // 写入出错时库里可能已经是 next，内存缓存不再可信，让出后由下一次激活从库里重读。
        match store::commit(&self.db, &self.id, ctx.fence(), next).await {
            Ok(true) => {
                self.value = next;
                self.unsettled = false;
                Ok(next)
            }
            Ok(false) => {
                ctx.supersede();
                Err(superseded(&self.id))
            }
            Err(error) => {
                ctx.supersede();
                Err(error.into())
            }
        }
    }
}

fn superseded(id: &str) -> AppErr {
    AppErr::conflict(format!("counter {id} is owned by a newer activation"))
}
