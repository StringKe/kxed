use super::login::{consume_code, release_challenge, reserve_challenge};
use super::{unavailable, user_id, TenantAccounts, TOTP_ENROLLMENT_SECONDS};
use crate::db;
use crate::totp;
use kxed::plugins::auth::sea_orm::TransactionTrait;
use kxed::plugins::livecell::fly::account::{AccountError, TotpEnrollment};
use kxed::plugins::livecell::Viewer;

impl TenantAccounts {
    /// 新密钥与恢复码先以待启用状态保存，确认之前旧的第二因素保持不变。待启用的密钥有期限，
    /// 一份泄露的启用页面不能在很久以后再被拿来绑定。
    pub(super) async fn start_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<TotpEnrollment, AccountError> {
        let user = user_id(viewer)?;
        self.confirm_password(user, password).await?;
        let row = db::one(
            &self.db,
            "SELECT username, totp_secret IS NOT NULL AS totp FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?;
        let enabled: i64 = row.try_get("", "totp").map_err(unavailable)?;
        if enabled != 0 {
            return Err(AccountError::Conflict);
        }
        let username: String = row.try_get("", "username").map_err(unavailable)?;
        let secret = db::random_bytes::<20>().ok_or(AccountError::Unavailable)?;
        let sealed = self
            .secrets
            .seal(user, &secret)
            .ok_or(AccountError::Unavailable)?;
        let codes = (0..totp::RECOVERY_CODES)
            .map(|_| {
                let code = totp::recovery_code(db::random_bytes()?);
                let salt = db::random_bytes::<{ totp::RECOVERY_SALT_BYTES }>()?;
                let digest = totp::recovery_digest(&salt, &code)?;
                Some((code, const_hex::encode(salt), digest))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        db::execute(
            &txn,
            "UPDATE fly_users SET totp_pending = ?, totp_pending_expires = ? WHERE id = ?",
            vec![
                sealed.into(),
                (db::now() + TOTP_ENROLLMENT_SECONDS).into(),
                user.into(),
            ],
        )
        .await
        .map_err(unavailable)?;
        db::execute(
            &txn,
            "DELETE FROM fly_recovery_codes WHERE user_id = ? AND pending = 1",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        for (_, salt, digest) in &codes {
            db::execute(
                &txn,
                "INSERT INTO fly_recovery_codes (user_id, salt, code_hash, pending) VALUES (?, ?, ?, 1)",
                vec![user.into(), salt.as_str().into(), digest.as_str().into()],
            )
            .await
            .map_err(unavailable)?;
        }
        txn.commit().await.map_err(unavailable)?;
        Ok(TotpEnrollment {
            secret: totp::encoded_secret(&secret),
            uri: totp::provisioning_uri(&username, &secret),
            recovery_codes: codes.into_iter().map(|(code, _, _)| code).collect(),
        })
    }

    /// 启用、换恢复码与换安全戳在同一事务内完成：旧 session 失效，待启用的码只在这一刻转正。
    /// 确认码与登录的第二因素共用一份失败计数，6 位码不能无限次猜。
    pub(super) async fn activate_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        if !reserve_challenge(&self.db, user, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let row = db::one(
            &self.db,
            "SELECT totp_pending, totp_pending_expires FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?;
        let pending: Option<String> = row.try_get("", "totp_pending").map_err(unavailable)?;
        let expires: i64 = row
            .try_get("", "totp_pending_expires")
            .map_err(unavailable)?;
        let pending = pending.ok_or(AccountError::Conflict)?;
        let now = db::now();
        if expires <= now {
            self.discard_enrollment(user).await?;
            return Err(AccountError::Conflict);
        }
        let secret = self.open_secret(user, &pending)?;
        let step = totp::matching_step(&secret, code.trim(), now)
            .ok_or(AccountError::InvalidCredentials)?;
        let stamp = db::new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let activated = db::execute(&txn, "UPDATE fly_users SET totp_secret = totp_pending, totp_pending = NULL, totp_pending_expires = 0, totp_last_step = ?, stamp = ? WHERE id = ? AND totp_pending = ? AND totp_pending_expires > ?", vec![step.into(), stamp.into(), user.into(), pending.into(), now.into()]).await.map_err(unavailable)?;
        if activated != 1 {
            return Err(AccountError::Conflict);
        }
        db::execute(
            &txn,
            "DELETE FROM fly_recovery_codes WHERE user_id = ? AND pending = 0",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        db::execute(
            &txn,
            "UPDATE fly_recovery_codes SET pending = 0 WHERE user_id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)?;
        release_challenge(&self.db, user).await.map_err(unavailable)
    }

    /// 过期的待启用密钥与它的恢复码一起清掉，页面提示重新开始启用。
    async fn discard_enrollment(&self, user: i64) -> Result<(), AccountError> {
        let txn = self.db.begin().await.map_err(unavailable)?;
        db::execute(
            &txn,
            "UPDATE fly_users SET totp_pending = NULL, totp_pending_expires = 0 WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        db::execute(
            &txn,
            "DELETE FROM fly_recovery_codes WHERE user_id = ? AND pending = 1",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)
    }

    pub(super) async fn remove_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        self.confirm_password(user, password).await?;
        let row = db::one(
            &self.db,
            "SELECT totp_secret FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?;
        let sealed: Option<String> = row.try_get("", "totp_secret").map_err(unavailable)?;
        let sealed = sealed.ok_or(AccountError::Conflict)?;
        let secret = self.open_secret(user, &sealed)?;
        if !consume_code(&self.db, user, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        let stamp = db::new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        db::execute(&txn, "UPDATE fly_users SET totp_secret = NULL, totp_pending = NULL, totp_pending_expires = 0, totp_last_step = 0, stamp = ? WHERE id = ?", vec![stamp.into(), user.into()]).await.map_err(unavailable)?;
        db::execute(
            &txn,
            "DELETE FROM fly_recovery_codes WHERE user_id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)
    }
}
