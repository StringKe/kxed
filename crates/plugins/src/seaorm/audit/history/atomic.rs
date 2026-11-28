//! 锁读修改前记录、写入审计日志与业务语句置于同一事务：语句失败（跨租户 404、版本冲突 409、约束冲突）时审计日志一并回滚。
//! 传入句柄已是事务时，`begin` 开启保存点，失败仅回滚该子段。

use super::super::Audited;
use crate::seaorm::AsConnection;
use sea_orm::{
    ActiveModelBehavior, ActiveModelTrait, DatabaseTransaction, DbErr, EntityTrait, IntoActiveModel,
};

type ModelOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Model;

/// `$history`（实体声明了 `history`）为真时在 `$db` 上开事务、以事务执行 `$body` 并按结果提交或回滚，否则直接在 `$db` 上执行。
/// `$body` 放进 async 块，里面的 `?` 不跳过提交与回滚。
macro_rules! recorded {
    ($history:expr, $db:expr, |$conn:ident| $body:expr) => {{
        let db = $db;
        if $history {
            let transaction = ::sea_orm::TransactionTrait::begin(db).await?;
            let outcome = async {
                let $conn = &transaction;
                $body
            }
            .await;
            $crate::seaorm::audit::history::finish(transaction, outcome).await
        } else {
            let $conn = db;
            async { $body }.await
        }
    }};
}
pub(crate) use recorded;

pub(crate) async fn finish<T, E: From<DbErr>>(
    transaction: DatabaseTransaction,
    outcome: Result<T, E>,
) -> Result<T, E> {
    match outcome {
        Ok(value) => {
            transaction.commit().await?;
            Ok(value)
        }
        Err(error) => {
            // 回滚失败时连接已断，事务随之作废；首因比回滚失败更有用。
            if let Err(rollback) = transaction.rollback().await {
                crate::seaorm::connection::cause::warn("audit history rollback failed", &rollback);
            }
            Err(error)
        }
    }
}

/// `#[audit(history)]` 实体（不带 `#[tenant]`）上 `model.update(db)` 的实现，固有方法优先于 `ActiveModelTrait::update`。
#[doc(hidden)]
pub async fn update_recorded<A>(model: A, db: &impl AsConnection) -> Result<ModelOf<A>, DbErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: Audited,
    ModelOf<A>: IntoActiveModel<A>,
{
    recorded!(
        <A::Entity as Audited>::HISTORY,
        db.as_connection(),
        |conn| ActiveModelTrait::update(model, conn).await
    )
}

/// 同 [`update_recorded`]，对应 `model.save(db)`。
#[doc(hidden)]
pub async fn save_recorded<A>(model: A, db: &impl AsConnection) -> Result<A, DbErr>
where
    A: ActiveModelTrait + ActiveModelBehavior + Send,
    A::Entity: Audited,
    ModelOf<A>: IntoActiveModel<A>,
{
    recorded!(
        <A::Entity as Audited>::HISTORY,
        db.as_connection(),
        |conn| ActiveModelTrait::save(model, conn).await
    )
}
