use super::login::consume_code;
use super::{unavailable, user_id, TenantAccounts};
use crate::db;
use crate::totp;
use kxed::plugins::auth::sea_orm::TransactionTrait;
use kxed::plugins::livecell::fly::account::{AccountError, TotpEnrollment};
use kxed::plugins::livecell::Viewer;

impl TenantAccounts {
    /// 新密钥与恢复码先以待启用状态保存，确认之前旧的第二因素保持不变。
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
        let codes = (0..totp::RECOVERY_CODES)
            .map(|_| db::random_bytes::<5>().map(totp::recovery_code))
            .collect::<Option<Vec<_>>>()
            .ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        db::execute(
            &txn,
            "UPDATE fly_users SET totp_pending = ? WHERE id = ?",
            vec![const_hex::encode(secret).into(), user.into()],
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
        for code in &codes {
            db::execute(
                &txn,
                "INSERT INTO fly_recovery_codes (user_id, code_hash, pending) VALUES (?, ?, 1)",
                vec![user.into(), totp::recovery_digest(code).into()],
            )
            .await
            .map_err(unavailable)?;
        }
        txn.commit().await.map_err(unavailable)?;
        Ok(TotpEnrollment {
            secret: totp::encoded_secret(&secret),
            uri: totp::provisioning_uri(&username, &secret),
            recovery_codes: codes,
        })
    }

    /// 启用、换恢复码与换安全戳在同一事务内完成：旧 session 失效，待启用的码只在这一刻转正。
    pub(super) async fn activate_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        let row = db::one(
            &self.db,
            "SELECT totp_pending FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?;
        let pending: Option<String> = row.try_get("", "totp_pending").map_err(unavailable)?;
        let pending = pending.ok_or(AccountError::Conflict)?;
        let secret = const_hex::decode(&pending).map_err(|_| AccountError::Unavailable)?;
        let step = totp::matching_step(&secret, code.trim(), db::now())
            .ok_or(AccountError::InvalidCredentials)?;
        let stamp = db::new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        let activated = db::execute(&txn, "UPDATE fly_users SET totp_secret = totp_pending, totp_pending = NULL, totp_last_step = ?, stamp = ? WHERE id = ? AND totp_pending = ?", vec![step.into(), stamp.into(), user.into(), pending.into()]).await.map_err(unavailable)?;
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
        let secret: Option<String> = row.try_get("", "totp_secret").map_err(unavailable)?;
        let secret = secret.ok_or(AccountError::Conflict)?;
        if !consume_code(&self.db, user, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        let stamp = db::new_stamp().ok_or(AccountError::Unavailable)?;
        let txn = self.db.begin().await.map_err(unavailable)?;
        db::execute(&txn, "UPDATE fly_users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = 0, stamp = ? WHERE id = ?", vec![stamp.into(), user.into()]).await.map_err(unavailable)?;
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
