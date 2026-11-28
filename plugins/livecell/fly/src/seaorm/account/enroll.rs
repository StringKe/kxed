use super::limits::{release_challenge, reserve_challenge};
use super::login::consume_code;
use super::tables::{recovery_code, user};
use super::{
    codes, new_stamp, now, random_bytes, unavailable, SeaOrmAccountService, TOTP_ENROLLMENT_SECONDS,
};
use crate::account::{AccountError, PendingTotp};
use kxed_livecell_sdui::Viewer;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set, TransactionTrait};

/// 待启用的恢复码与启用后的恢复码同表，`pending` 区分；转正之前旧的 TOTP 密钥与恢复码保持不变。
async fn insert_codes<C: ConnectionTrait>(
    db: &C,
    id: i64,
    codes: &[(String, String, String)],
) -> Result<(), AccountError> {
    for (_, salt, digest) in codes {
        let row = recovery_code::ActiveModel {
            user_id: Set(id),
            salt: Set(salt.clone()),
            code_hash: Set(digest.clone()),
            pending: Set(true),
            ..Default::default()
        };
        recovery_code::Entity::insert(row)
            .exec_without_returning(db)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}

async fn delete_codes<C: ConnectionTrait>(
    db: &C,
    id: i64,
    pending: Option<bool>,
) -> Result<(), AccountError> {
    let mut delete =
        recovery_code::Entity::delete_many().filter(recovery_code::Column::UserId.eq(id));
    if let Some(pending) = pending {
        delete = delete.filter(recovery_code::Column::Pending.eq(pending));
    }
    delete.exec(db).await.map(drop).map_err(unavailable)
}

fn fresh_codes() -> Result<Vec<(String, String, String)>, AccountError> {
    (0..codes::RECOVERY_CODES)
        .map(|_| {
            let code = codes::recovery_code(random_bytes()?);
            let salt = random_bytes::<{ codes::RECOVERY_SALT_BYTES }>()?;
            let digest = codes::recovery_digest(&salt, &code)?;
            Some((code, const_hex::encode(salt), digest))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(AccountError::Unavailable)
}

impl SeaOrmAccountService {
    /// 新密钥与恢复码先以待启用状态保存。待启用的密钥有期限，一份泄露的启用页面不能在很久以后再被拿来绑定。
    pub(super) async fn start_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        let id = self.user_id(viewer)?;
        self.recheck_password(id, password).await?;
        let found = self.active_user(id).await?;
        if found.totp_secret.is_some() {
            return Err(AccountError::Conflict);
        }
        let secret =
            random_bytes::<{ codes::TOTP_SECRET_BYTES }>().ok_or(AccountError::Unavailable)?;
        let sealed = self
            .sealer
            .seal(id, &secret)
            .ok_or(AccountError::Unavailable)?;
        let codes = fresh_codes()?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let started = user::Entity::update_many()
            .col_expr(user::Column::TotpPending, Expr::val(sealed))
            .col_expr(
                user::Column::TotpPendingExpires,
                Expr::val(now() + TOTP_ENROLLMENT_SECONDS),
            )
            .filter(user::Column::Id.eq(id))
            .filter(user::Column::Disabled.eq(false))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        if started.rows_affected != 1 {
            return Err(AccountError::Denied);
        }
        delete_codes(&txn, id, Some(true)).await?;
        insert_codes(&txn, id, &codes).await?;
        txn.commit().await.map_err(unavailable)?;
        Ok(PendingTotp {
            secret: codes::encoded_secret(&secret),
            uri: codes::provisioning_uri(&self.issuer, &found.username, &secret),
            recovery_codes: codes.into_iter().map(|(code, _, _)| code).collect(),
        })
    }

    /// 启用、换恢复码与换安全戳在同一事务内完成：旧 session 失效，待启用的码只在这一刻转正。
    /// 确认码与登录的两步验证共用一份失败计数，6 位码不能无限次猜。
    pub(super) async fn activate_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        let found = self.active_user(id).await?;
        if !reserve_challenge(&self.db, id, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let pending = found.totp_pending.ok_or(AccountError::Conflict)?;
        let now = now();
        if found.totp_pending_expires <= now {
            self.discard_enrollment(id).await?;
            return Err(AccountError::Conflict);
        }
        let secret = self.open_secret(id, &pending)?;
        let step = codes::matching_step(&secret, code.trim(), now)
            .ok_or(AccountError::InvalidCredentials)?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let activated = user::Entity::update_many()
            .col_expr(
                user::Column::TotpSecret,
                Expr::col(user::Column::TotpPending),
            )
            .col_expr(user::Column::TotpPending, Expr::val(Option::<String>::None))
            .col_expr(user::Column::TotpPendingExpires, Expr::val(0_i64))
            .col_expr(user::Column::TotpLastStep, Expr::val(step))
            .col_expr(user::Column::Stamp, Expr::val(stamp))
            .filter(user::Column::Id.eq(id))
            .filter(user::Column::Disabled.eq(false))
            .filter(user::Column::TotpPending.eq(pending))
            .filter(user::Column::TotpPendingExpires.gt(now))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        if activated.rows_affected != 1 {
            return Err(AccountError::Conflict);
        }
        delete_codes(&txn, id, Some(false)).await?;
        recovery_code::Entity::update_many()
            .col_expr(recovery_code::Column::Pending, Expr::val(false))
            .filter(recovery_code::Column::UserId.eq(id))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        release_challenge(&self.db, id).await.map_err(unavailable)
    }

    /// 过期的待启用密钥与它的恢复码一起清掉，页面提示重新开始启用。
    async fn discard_enrollment(&self, id: i64) -> Result<(), AccountError> {
        let txn = self.db.begin().await.map_err(unavailable)?;
        user::Entity::update_many()
            .col_expr(user::Column::TotpPending, Expr::val(Option::<String>::None))
            .col_expr(user::Column::TotpPendingExpires, Expr::val(0_i64))
            .filter(user::Column::Id.eq(id))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        delete_codes(&txn, id, Some(true)).await?;
        txn.commit().await.map_err(unavailable)
    }

    /// 密码复核成功会清零复核计数，所以验证码另占两步验证的失败计数，带着正确密码也不能无限次猜码。
    pub(super) async fn remove_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        self.recheck_password(id, password).await?;
        let sealed = self
            .active_user(id)
            .await?
            .totp_secret
            .ok_or(AccountError::Conflict)?;
        if !reserve_challenge(&self.db, id, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let secret = self.open_secret(id, &sealed)?;
        if !consume_code(&self.db, id, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        self.replace_totp(id, None, true).await?;
        release_challenge(&self.db, id).await.map_err(unavailable)
    }

    /// 把旧系统里已绑定的 TOTP 密钥迁入：加密落库、清掉待启用状态与恢复码并换安全戳。账户不存在返回 `NotFound`。
    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        let sealed = self
            .sealer
            .seal(user, secret)
            .ok_or(AccountError::Unavailable)?;
        self.replace_totp(user, Some(sealed), false).await
    }

    /// 管理员清除两步验证：用户丢了验证器与恢复码时没有别的恢复通道。清除后只凭密码登录，账户不存在返回 `NotFound`。
    pub async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        self.replace_totp(user, None, false).await?;
        release_challenge(&self.db, user).await.map_err(unavailable)
    }

    /// 换密钥、清恢复码与换安全戳在同一事务内：只成一半时旧恢复码还能通过两步验证，或旧 session 还带着旧的两步验证状态。
    async fn replace_totp(
        &self,
        id: i64,
        sealed: Option<String>,
        active_only: bool,
    ) -> Result<(), AccountError> {
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut query = user::Entity::update_many()
            .col_expr(user::Column::TotpSecret, Expr::val(sealed))
            .col_expr(user::Column::TotpPending, Expr::val(Option::<String>::None))
            .col_expr(user::Column::TotpPendingExpires, Expr::val(0_i64))
            .col_expr(user::Column::TotpLastStep, Expr::val(0_i64))
            .col_expr(user::Column::Stamp, Expr::val(stamp))
            .filter(user::Column::Id.eq(id));
        if active_only {
            query = query.filter(user::Column::Disabled.eq(false));
        }
        let updated = query.exec(&txn).await.map_err(unavailable)?;
        if updated.rows_affected != 1 {
            return Err(if active_only {
                AccountError::Denied
            } else {
                AccountError::NotFound
            });
        }
        delete_codes(&txn, id, None).await?;
        txn.commit().await.map_err(unavailable)
    }
}
