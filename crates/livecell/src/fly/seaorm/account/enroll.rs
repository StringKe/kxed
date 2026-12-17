use super::limits::{release_challenge, reserve_challenge};
use super::login::consume_code;
use super::tables::{AccountTables, RecoveryCodeCol, UserCol};
use super::{new_stamp, now, unavailable, SeaOrmAccountService, TOTP_ENROLLMENT_SECONDS};
use crate::fly::account::{
    AccountError, AccountPrincipal, PendingTotp, RecoveryCodeEntry, TotpEngine, RECOVERY_CODES,
};
use crate::sdui::Viewer;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};

/// 待启用的恢复码与启用后的恢复码同表，`pending` 区分；转正之前旧的 TOTP 密钥与恢复码保持不变。
async fn insert_codes<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
    codes: &[RecoveryCodeEntry],
    pending: bool,
) -> Result<(), AccountError> {
    if codes.is_empty() {
        return Ok(());
    }
    let mut insert = Query::insert();
    insert.into_table(tables.recovery_codes_iden()).columns([
        RecoveryCodeCol::Id,
        RecoveryCodeCol::UserId,
        RecoveryCodeCol::Salt,
        RecoveryCodeCol::CodeHash,
        RecoveryCodeCol::Pending,
    ]);
    for entry in codes {
        let code_id = kxed_utils::id::next_id_i64();
        insert.values_panic([
            code_id.into(),
            id.into(),
            entry.salt_hex.clone().into(),
            entry.digest_hex.clone().into(),
            pending.into(),
        ]);
    }
    db.execute(&insert).await.map_err(unavailable)?;
    Ok(())
}

async fn delete_codes<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
    pending: Option<bool>,
) -> Result<(), AccountError> {
    let mut delete = Query::delete();
    delete
        .from_table(tables.recovery_codes_iden())
        .and_where(Expr::col(RecoveryCodeCol::UserId).eq(id));
    if let Some(pending) = pending {
        delete.and_where(Expr::col(RecoveryCodeCol::Pending).eq(pending));
    }
    db.execute(&delete).await.map(drop).map_err(unavailable)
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
        self.start_totp_for_id(id).await
    }

    /// 强制两步验证合规流程使用：调用方已校验有效会话与强制策略，跳过重复密码核验直接生成待确认密钥。
    pub(super) async fn start_forced_totp(
        &self,
        viewer: &Viewer,
    ) -> Result<PendingTotp, AccountError> {
        let id = self.user_id(viewer)?;
        self.start_totp_for_id(id).await
    }

    async fn start_totp_for_id(&self, id: i64) -> Result<PendingTotp, AccountError> {
        let found = self.active_user(id).await?;
        if found.totp_secret.is_some() {
            return Err(AccountError::Conflict);
        }
        let secret = TotpEngine::generate_secret()?;
        let sealed = self
            .sealer
            .seal(id, &secret)
            .ok_or(AccountError::Unavailable)?;
        let codes = TotpEngine::generate_recovery_codes(RECOVERY_CODES)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::TotpPending, sealed)
            .value(UserCol::TotpPendingExpires, now() + TOTP_ENROLLMENT_SECONDS)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::Disabled).eq(false));
        let started = txn.execute(&update).await.map_err(unavailable)?;
        if started.rows_affected() != 1 {
            return Err(AccountError::Denied);
        }
        delete_codes(&txn, &self.tables, id, Some(true)).await?;
        insert_codes(&txn, &self.tables, id, &codes, true).await?;
        txn.commit().await.map_err(unavailable)?;
        let engine = TotpEngine::new(&self.issuer);
        Ok(PendingTotp {
            secret: TotpEngine::encode_secret(&secret),
            uri: engine.provisioning_uri(&found.username, &secret),
            recovery_codes: codes.into_iter().map(|entry| entry.plaintext).collect(),
        })
    }

    /// 启用、换恢复码与换安全戳在同一事务内完成：旧 session 失效，待启用的码只在这一刻转正。
    pub(super) async fn activate_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        let found = self.active_user(id).await?;
        if !reserve_challenge(&self.db, &self.tables, id, None)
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
        let step =
            TotpEngine::verify_code(&secret, code, now).ok_or(AccountError::InvalidCredentials)?;
        let stamp = new_stamp()?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::TotpSecret, Expr::col(UserCol::TotpPending))
            .value(UserCol::TotpPending, Option::<String>::None)
            .value(UserCol::TotpPendingExpires, 0_i64)
            .value(UserCol::TotpLastStep, step)
            .value(UserCol::Stamp, stamp)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::Disabled).eq(false))
            .and_where(Expr::col(UserCol::TotpPending).eq(pending))
            .and_where(Expr::col(UserCol::TotpPendingExpires).gt(now));
        let activated = txn.execute(&update).await.map_err(unavailable)?;
        if activated.rows_affected() != 1 {
            return Err(AccountError::Conflict);
        }
        delete_codes(&txn, &self.tables, id, Some(false)).await?;
        let mut promote = Query::update();
        promote
            .table(self.tables.recovery_codes_iden())
            .value(RecoveryCodeCol::Pending, false)
            .and_where(Expr::col(RecoveryCodeCol::UserId).eq(id));
        txn.execute(&promote).await.map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        release_challenge(&self.db, &self.tables, id)
            .await
            .map_err(unavailable)
    }

    async fn discard_enrollment(&self, id: i64) -> Result<(), AccountError> {
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::TotpPending, Option::<String>::None)
            .value(UserCol::TotpPendingExpires, 0_i64)
            .and_where(Expr::col(UserCol::Id).eq(id));
        txn.execute(&update).await.map_err(unavailable)?;
        delete_codes(&txn, &self.tables, id, Some(true)).await?;
        txn.commit().await.map_err(unavailable)
    }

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
        if !reserve_challenge(&self.db, &self.tables, id, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let secret = self.open_secret(id, &sealed)?;
        if !consume_code(&self.db, &self.tables, id, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        self.replace_totp(id, None, true).await?;
        release_challenge(&self.db, &self.tables, id)
            .await
            .map_err(unavailable)
    }

    /// 校验当前 6 位 TOTP 验证码后在事务内推进时间步、作废旧恢复码并写入新一批恢复码。
    pub(super) async fn regenerate_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        let id = self.user_id(viewer)?;
        let sealed = self
            .active_user(id)
            .await?
            .totp_secret
            .ok_or(AccountError::Conflict)?;
        if !reserve_challenge(&self.db, &self.tables, id, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let trimmed = code.trim();
        if !TotpEngine::is_totp_code(trimmed) {
            return Err(AccountError::InvalidCredentials);
        }
        let secret = self.open_secret(id, &sealed)?;
        let step = TotpEngine::verify_code(&secret, trimmed, now())
            .ok_or(AccountError::InvalidCredentials)?;
        let codes = TotpEngine::generate_recovery_codes(RECOVERY_CODES)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut advance = Query::update();
        advance
            .table(self.tables.users_iden())
            .value(UserCol::TotpLastStep, step)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::Disabled).eq(false))
            .and_where(Expr::col(UserCol::TotpSecret).is_not_null())
            .and_where(Expr::col(UserCol::TotpLastStep).lt(step));
        let advanced = txn.execute(&advance).await.map_err(unavailable)?;
        if advanced.rows_affected() != 1 {
            return Err(AccountError::InvalidCredentials);
        }
        delete_codes(&txn, &self.tables, id, Some(false)).await?;
        insert_codes(&txn, &self.tables, id, &codes, false).await?;
        txn.commit().await.map_err(unavailable)?;
        release_challenge(&self.db, &self.tables, id)
            .await
            .map_err(unavailable)?;
        Ok(codes.into_iter().map(|entry| entry.plaintext).collect())
    }

    pub(super) async fn current_principal_of(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        let id = self.user_id(viewer)?;
        let found = self.active_user(id).await?;
        Ok(Some(AccountPrincipal {
            subject: found.id.to_string(),
            security_stamp: found.stamp,
        }))
    }

    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        let sealed = self
            .sealer
            .seal(user, secret)
            .ok_or(AccountError::Unavailable)?;
        self.replace_totp(user, Some(sealed), false).await
    }

    pub async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        self.replace_totp(user, None, false).await?;
        release_challenge(&self.db, &self.tables, user)
            .await
            .map_err(unavailable)
    }

    async fn replace_totp(
        &self,
        id: i64,
        sealed: Option<String>,
        active_only: bool,
    ) -> Result<(), AccountError> {
        let stamp = new_stamp()?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::TotpSecret, sealed)
            .value(UserCol::TotpPending, Option::<String>::None)
            .value(UserCol::TotpPendingExpires, 0_i64)
            .value(UserCol::TotpLastStep, 0_i64)
            .value(UserCol::Stamp, stamp)
            .and_where(Expr::col(UserCol::Id).eq(id));
        if active_only {
            update.and_where(Expr::col(UserCol::Disabled).eq(false));
        }
        let updated = txn.execute(&update).await.map_err(unavailable)?;
        if updated.rows_affected() != 1 {
            return Err(if active_only {
                AccountError::Denied
            } else {
                AccountError::NotFound
            });
        }
        delete_codes(&txn, &self.tables, id, None).await?;
        txn.commit().await.map_err(unavailable)
    }
}
