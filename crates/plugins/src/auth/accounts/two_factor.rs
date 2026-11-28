//! `TwoFactorAccounts` 与 `TotpAccounts` 的 SeaORM 实现：登录第二步直接收 `&SeaOrmAccounts`，TOTP 管理经 `totp_setup()` 绑定这张表。

use super::entity::{user_recovery_codes, users};
use super::{new_stamp, unavailable, user_id, SeaOrmAccounts};
use crate::auth::stateful::store::begin_detached;
use crate::auth::{
    matches_recovery_code, AuthError, StoredTotp, TotpAccounts, TotpSecret, TotpSetup,
    TwoFactorAccounts, UnavailableCause,
};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set, TransactionOptions};

impl SeaOrmAccounts {
    /// 绑定这张账户表的 TOTP 管理入口：`ctx.accounts()?.totp_setup().begin(&identity, issuer, &user.username)`，四个方法都不必另传账户表。
    pub fn totp_setup(&self) -> TotpSetup<SeaOrmAccounts> {
        let guard = self.sessions.guard();
        TotpSetup::bound(
            self.signer.clone(),
            guard,
            self.limiter.clone(),
            self.clone(),
        )
    }
}

/// 先删除该账户现有的全部恢复码摘要再写入新集合，确保停用与重新启用并发时不残留孤立摘要。
async fn replace_codes<C: ConnectionTrait>(
    db: &C,
    id: i64,
    hashes: Vec<String>,
) -> Result<(), AuthError> {
    user_recovery_codes::Entity::delete_many()
        .filter(user_recovery_codes::Column::UserId.eq(id))
        .exec(db)
        .await
        .map_err(unavailable)?;
    for code_hash in hashes {
        let row = user_recovery_codes::ActiveModel {
            user_id: Set(id),
            code_hash: Set(code_hash),
            ..Default::default()
        };
        user_recovery_codes::Entity::insert(row)
            .exec_without_returning(db)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}

impl SeaOrmAccounts {
    async fn revoke_after_totp_change(&self, subject: &str) {
        if let Err(error) = self
            .sessions
            .revoke(subject, crate::auth::RevokeScope::All)
            .await
        {
            tracing::warn!(%error, "TOTP change committed but revoking auth records failed; the security stamp invalidates old credentials");
        }
    }

    /// 两步验证通过后顺带将先前密钥加密的 TOTP 密文重加密为当前 `app.key`；写回失败不影响本次登录，留待后续登录或 `auth totp rekey` 处理。
    async fn reseal_after_login(&self, id: i64) {
        let written = match self.table.find(&id.to_string()).await {
            Ok(Some(users::Model {
                totp_secret: Some(sealed),
                ..
            })) => self.reseal_row(id, &sealed).await,
            Ok(_) => Ok(0),
            Err(error) => Err(error),
        };
        if let Err(error) = written {
            tracing::warn!(%error, "totp secret re-encryption is deferred to the next sign-in");
        }
    }
}

impl TwoFactorAccounts for SeaOrmAccounts {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        Ok(self
            .table
            .find(subject)
            .await?
            .filter(|user| !user.disabled)
            .map(|user| user.security_stamp))
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let Some(user) = self.table.find(subject).await?.filter(|u| !u.disabled) else {
            return Ok(None);
        };
        let Some(sealed) = user.totp_secret else {
            return Ok(None);
        };
        let secret = TotpSecret::from_base32(&self.open(user.id, &sealed)?).map_err(|error| {
            AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, error)
        })?;
        Ok(Some(StoredTotp {
            secret,
            last_step: Some(user.totp_last_step),
        }))
    }

    async fn advance_totp(&self, subject: &str, step: i64) -> Result<bool, AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let advance = users::Entity::update_many()
            .col_expr(users::Column::TotpLastStep, Expr::val(step))
            .filter(users::Column::Id.eq(id))
            .filter(users::Column::Disabled.eq(false))
            .filter(users::Column::TotpSecret.is_not_null())
            .filter(users::Column::TotpLastStep.lt(step))
            .exec(self.db());
        let advanced = self
            .bounded(async { advance.await.map_err(unavailable) })
            .await?;
        if advanced.rows_affected != 1 {
            return Ok(false);
        }
        self.reseal_after_login(id).await;
        Ok(true)
    }

    /// 按 id 删除，只有删到那一行的请求得到 `true`，同一个码并发提交只成立一次；停用账户或停用 TOTP 后恢复码一律不认。
    async fn consume_recovery_code(&self, subject: &str, code: &str) -> Result<bool, AuthError> {
        let Some(user) = self.table.find(subject).await?.filter(|u| !u.disabled) else {
            return Ok(false);
        };
        if user.totp_secret.is_none() {
            return Ok(false);
        }
        let query = user_recovery_codes::Entity::find()
            .filter(user_recovery_codes::Column::UserId.eq(user.id))
            .all(self.db());
        let rows = self
            .bounded(async { query.await.map_err(unavailable) })
            .await?;
        let Some(matched) = rows
            .into_iter()
            .find(|row| matches_recovery_code(code, &row.code_hash))
        else {
            return Ok(false);
        };
        let remove = user_recovery_codes::Entity::delete_many()
            .filter(user_recovery_codes::Column::Id.eq(matched.id))
            .exec(self.db());
        let removed = self
            .bounded(async { remove.await.map_err(unavailable) })
            .await?;
        if removed.rows_affected != 1 {
            return Ok(false);
        }
        self.reseal_after_login(user.id).await;
        Ok(true)
    }
}

impl TotpAccounts for SeaOrmAccounts {
    /// 条件 `totp_secret IS NULL` 让并发确认只有一个更新到行；没更新到时事务随 drop 回滚，不写恢复码。
    async fn enable_totp(
        &self,
        subject: &str,
        secret: &TotpSecret,
        step: i64,
        recovery_hashes: Vec<String>,
    ) -> Result<bool, AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let sealed = self.seal(id, &secret.base32())?;
        let stamp = new_stamp()?;
        let enabled = self
            .bounded(async {
                let transaction = begin_detached(self.db(), TransactionOptions::default()).await?;
                let enabled = users::Entity::update_many()
                    .col_expr(users::Column::TotpSecret, Expr::val(sealed))
                    .col_expr(users::Column::TotpLastStep, Expr::val(step))
                    .col_expr(users::Column::SecurityStamp, Expr::val(stamp))
                    .filter(users::Column::Id.eq(id))
                    .filter(users::Column::Disabled.eq(false))
                    .filter(users::Column::TotpSecret.is_null())
                    .exec(&transaction)
                    .await
                    .map_err(unavailable)?;
                if enabled.rows_affected != 1 {
                    return Ok(false);
                }
                replace_codes(&transaction, id, recovery_hashes).await?;
                transaction.commit().await.map_err(unavailable)?;
                Ok::<_, AuthError>(true)
            })
            .await?;
        if enabled {
            self.revoke_after_totp_change(subject).await;
        }
        Ok(enabled)
    }

    async fn disable_totp(&self, subject: &str) -> Result<(), AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(());
        };
        let stamp = new_stamp()?;
        let disabled = self
            .bounded(async {
                let transaction = begin_detached(self.db(), TransactionOptions::default()).await?;
                let disabled = users::Entity::update_many()
                    .col_expr(users::Column::TotpSecret, Expr::val(Option::<String>::None))
                    .col_expr(users::Column::TotpLastStep, Expr::val(0_i64))
                    .col_expr(users::Column::SecurityStamp, Expr::val(stamp))
                    .filter(users::Column::Id.eq(id))
                    .filter(users::Column::Disabled.eq(false))
                    .filter(users::Column::TotpSecret.is_not_null())
                    .exec(&transaction)
                    .await
                    .map_err(unavailable)?;
                if disabled.rows_affected != 1 {
                    return Ok(false);
                }
                replace_codes(&transaction, id, Vec::new()).await?;
                transaction.commit().await.map_err(unavailable)?;
                Ok::<_, AuthError>(true)
            })
            .await?;
        if disabled {
            self.revoke_after_totp_change(subject).await;
        }
        Ok(())
    }

    async fn replace_recovery_codes(
        &self,
        subject: &str,
        recovery_hashes: Vec<String>,
    ) -> Result<bool, AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        self.bounded(async {
            let transaction = begin_detached(self.db(), TransactionOptions::default()).await?;
            let enabled = users::Entity::find_by_id(id)
                .filter(users::Column::Disabled.eq(false))
                .filter(users::Column::TotpSecret.is_not_null())
                .one(&transaction)
                .await
                .map_err(unavailable)?
                .is_some();
            if !enabled {
                return Ok(false);
            }
            replace_codes(&transaction, id, recovery_hashes).await?;
            transaction.commit().await.map_err(unavailable)?;
            Ok::<_, AuthError>(true)
        })
        .await
    }
}
