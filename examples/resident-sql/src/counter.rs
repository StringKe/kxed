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
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) enum CounterCall {
    Increment,
    Get,
}

#[kxed::resident(
    namespace = "resident_sql.counter",
    call = CounterCall,
    reply = i64,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "5m",
)]
impl Resident for Counter {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            let db = ctx
                .state::<DatabaseConnection>()
                .ok_or("SeaORM DatabaseConnection is not installed")?;
            let id = ctx.id().as_str().to_owned();
            store::ensure_table(&db).await.map_err(text)?;
            match store::claim(&db, &id, ctx.fence()).await.map_err(text)? {
                Some(value) => Ok(Counter { id, value, db }),
                None => {
                    ctx.supersede();
                    Err(format!("counter {id} is owned by a newer activation"))
                }
            }
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: CounterCall,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<i64, String>> {
        Box::pin(async move {
            match call {
                CounterCall::Get => Ok(self.value),
                CounterCall::Increment => {
                    let next = self.value + 1;
                    // 写入出错时库里可能已经是 next，内存缓存不再可信，让出后由下一次激活从库里重读。
                    match store::commit(&self.db, &self.id, ctx.fence(), next).await {
                        Ok(true) => {
                            self.value = next;
                            Ok(next)
                        }
                        Ok(false) => {
                            ctx.supersede();
                            Err(format!(
                                "counter {} was taken over by a newer owner",
                                self.id
                            ))
                        }
                        Err(error) => {
                            ctx.supersede();
                            Err(error.to_string())
                        }
                    }
                }
            }
        })
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
