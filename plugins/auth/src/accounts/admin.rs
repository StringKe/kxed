//! 运维与 seeder 用的账户查询、停用、删除与第二因素清除；`auth user` 与 `auth totp` 命令经它们写入。

use super::entity::{user_recovery_codes, users};
use super::login::normalized;
use super::schema::ACCOUNT_TABLE;
use super::{new_stamp, unavailable, user_id, SeaOrmAccounts};
use crate::stateful::store::begin_detached;
use crate::{AuthError, RevokeScope};
use kxed_core::database::same_table;
use kxed_core::{AppErr, Identity, StatusCode};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseTransaction, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, SqlErr, TransactionOptions,
};

impl SeaOrmAccounts {
    /// 按规整后的用户名查找，全角半角、大小写与首尾空白不影响结果；停用的账户照常返回。
    pub async fn find_by_username(&self, username: &str) -> Result<Option<users::Model>, AppErr> {
        let query = users::Entity::find()
            .filter(users::Column::Username.eq(normalized(username)))
            .one(self.db());
        Ok(self
            .bounded(async { query.await.map_err(unavailable) })
            .await?)
    }

    /// 按 id 升序取 id 大于 `after` 的至多 `limit` 个账户。
    pub async fn list(&self, after: Option<i64>, limit: u64) -> Result<Vec<users::Model>, AppErr> {
        let mut query = users::Entity::find().order_by_asc(users::Column::Id);
        if let Some(after) = after {
            query = query.filter(users::Column::Id.gt(after));
        }
        let query = query.limit(limit).all(self.db());
        Ok(self
            .bounded(async { query.await.map_err(unavailable) })
            .await?)
    }

    /// 停用与恢复都换安全戳，已签出的 token 在下一次认证时失效，停用期间登录 401；账户不存在返回 `false`。
    pub async fn set_disabled_of(&self, subject: &str, disabled: bool) -> Result<bool, AppErr> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let update = users::Entity::update_many()
            .col_expr(users::Column::Disabled, Expr::val(disabled))
            .col_expr(users::Column::SecurityStamp, Expr::val(new_stamp()?))
            .filter(users::Column::Id.eq(id))
            .exec(self.db());
        let updated = self
            .bounded(async { update.await.map_err(unavailable) })
            .await?;
        Ok(updated.rows_affected == 1)
    }

    /// 丢了验证器又用完恢复码的账户由运维清除第二因素：清密钥、恢复码并换安全戳，已签出的 token 与进行中的两步登录随之失效。
    /// 账户不存在返回 `false`。
    pub async fn reset_totp_of(&self, subject: &str) -> Result<bool, AppErr> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let stamp = new_stamp()?;
        let reset = self.bounded(async {
            let transaction = begin_detached(self.db(), TransactionOptions::default()).await?;
            let reset = users::Entity::update_many()
                .col_expr(users::Column::TotpSecret, Expr::val(Option::<String>::None))
                .col_expr(users::Column::TotpLastStep, Expr::val(0_i64))
                .col_expr(users::Column::SecurityStamp, Expr::val(stamp))
                .filter(users::Column::Id.eq(id))
                .exec(&transaction)
                .await
                .map_err(unavailable)?;
            if reset.rows_affected != 1 {
                return Ok(false);
            }
            user_recovery_codes::Entity::delete_many()
                .filter(user_recovery_codes::Column::UserId.eq(id))
                .exec(&transaction)
                .await
                .map_err(unavailable)?;
            transaction.commit().await.map_err(unavailable)?;
            Ok::<_, AuthError>(true)
        });
        Ok(reset.await?)
    }

    /// 当前登录者注销自己的账户，身份属于别的 guard 时 401；删除与撤销同 [`Self::delete_of`]。
    pub async fn delete(&self, identity: impl AsRef<Identity>) -> Result<bool, AppErr> {
        self.delete_of(self.subject(identity.as_ref())?).await
    }

    /// 一个事务删掉账户行与它的恢复码，用户名随即可以重新注册；之后撤销这个账户的全部认证记录。账户不存在返回 `false`。
    /// 业务表经外键引用这个账户时 409 `account_referenced`，账户不动：先删引用行，或改用 [`Self::delete_within_of`] 放进同一事务。
    /// 撤销失败只记 warn：账户行已经没了，validator 查不到账户照样让它的 token 与 session 失效。运维按账户 id 删除用它。
    pub async fn delete_of(&self, subject: &str) -> Result<bool, AppErr> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let deleted = self
            .bounded(async {
                let transaction = begin_detached(self.db(), TransactionOptions::default()).await?;
                if !remove(&transaction, id).await? {
                    return Ok(false);
                }
                transaction
                    .commit()
                    .await
                    .map_err(referenced_or_unavailable)?;
                Ok::<_, AppErr>(true)
            })
            .await?;
        if !deleted {
            return Ok(false);
        }
        if let Err(error) = self.sessions.revoke(subject, RevokeScope::All).await {
            tracing::warn!(%error, "auth records of the deleted account end at their next check");
        }
        Ok(true)
    }

    /// 当前登录者在应用自己的事务里注销账户，身份属于别的 guard 时 401 且不碰事务；删除、比对与错误码同 [`Self::delete_within_of`]。
    pub async fn delete_within(
        &self,
        transaction: &DatabaseTransaction,
        identity: impl AsRef<Identity>,
    ) -> Result<bool, AppErr> {
        self.delete_within_of(transaction, self.subject(identity.as_ref())?)
            .await
    }

    /// 在应用自己的事务里按账户 id 删账户行与恢复码，与业务表的删除一起提交或回滚；事务写法 `ctx.db()?.begin_write().await?`，开在别的库上 500
    /// `account_transaction_wrong_database`，比法与 Task 的 `.within` 相同：一侧取不到身份同样拒绝，两侧都是内存 SQLite 时不比对，TiDB 两个集群上的同名库无法区分，由部署保证；
    /// 其余错误码同 [`Self::delete_of`]，账户不存在返回 `false`。不撤销认证记录：提交后 validator 查不到账户，它的 token 与 session 在下一次认证时失效。
    pub async fn delete_within_of(
        &self,
        transaction: &DatabaseTransaction,
        subject: &str,
    ) -> Result<bool, AppErr> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        self.bounded(async {
            self.same_database(transaction).await?;
            remove(transaction, id).await
        })
        .await
    }

    /// 别的库里没有账户表时删除报存储不可用，有同名表时会静默删错行；两种都是配置错误，重试不会成功。
    async fn same_database(&self, transaction: &DatabaseTransaction) -> Result<(), AppErr> {
        if transaction.get_database_backend() == self.db().get_database_backend()
            && same_table(transaction, ACCOUNT_TABLE, self.table.identity.as_deref())
                .await
                .map_err(unavailable)?
        {
            return Ok(());
        }
        tracing::warn!("account deletion inside the caller's transaction was refused; the transaction is on another database than the account table");
        Err(
            AppErr::internal("the transaction is not on the database of the account table")
                .with_code("account_transaction_wrong_database"),
        )
    }
}

async fn remove<C: ConnectionTrait>(db: &C, id: i64) -> Result<bool, AppErr> {
    let deleted = users::Entity::delete_by_id(id)
        .exec(db)
        .await
        .map_err(referenced_or_unavailable)?;
    if deleted.rows_affected != 1 {
        return Ok(false);
    }
    user_recovery_codes::Entity::delete_many()
        .filter(user_recovery_codes::Column::UserId.eq(id))
        .exec(db)
        .await
        .map_err(unavailable)?;
    Ok(true)
}

/// 外键冲突说明业务表还有行引用这个账户，重试不会成功，按冲突而不是存储故障报出。
fn referenced_or_unavailable(error: DbErr) -> AppErr {
    if matches!(
        error.sql_err(),
        Some(SqlErr::ForeignKeyConstraintViolation(_))
    ) {
        AppErr::new(
            StatusCode::CONFLICT,
            "the account is still referenced by other rows; delete them first",
        )
        .with_code("account_referenced")
    } else {
        unavailable(error).into()
    }
}
