use super::limits::{self, MAX_ACCOUNT_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES};
use super::{unavailable, TenantAccounts, FAILURE_WINDOW_SECONDS, MAX_FAILURES};
use crate::db::{self, Db};
use crate::totp;
use kxed::plugins::auth::sea_orm::DbErr;
use kxed::plugins::livecell::fly::account::{
    AccountChallenge, AccountError, AccountLogin, AccountPrincipal,
};
use std::net::IpAddr;
use subtle::ConstantTimeEq;

/// 二次验证的失败计数放在账户行上：触发它要先知道密码，不存在按来源锁定别人的问题。
/// 校验前先占一次尝试额度，占不到就是限流；多个进程并发猜同一账户也不会越过上限。
pub(super) async fn reserve_challenge(
    db: &Db,
    user: i64,
    stamp: Option<&str>,
) -> Result<bool, DbErr> {
    let stamp_condition = if stamp.is_some() {
        " AND stamp = ?5"
    } else {
        ""
    };
    let sql = format!(
        "UPDATE fly_users SET challenge_failures = CASE WHEN challenge_window + ?2 <= ?1 THEN 1 ELSE challenge_failures + 1 END, \
         challenge_window = CASE WHEN challenge_window + ?2 <= ?1 THEN ?1 ELSE challenge_window END \
         WHERE id = ?3 AND (challenge_failures < ?4 OR challenge_window + ?2 <= ?1){stamp_condition}"
    );
    let mut values = vec![
        db::now().into(),
        FAILURE_WINDOW_SECONDS.into(),
        user.into(),
        MAX_FAILURES.into(),
    ];
    if let Some(stamp) = stamp {
        values.push(stamp.into());
    }
    Ok(db::execute(db, &sql, values).await? == 1)
}

pub(super) async fn release_challenge(db: &Db, user: i64) -> Result<(), DbErr> {
    db::execute(
        db,
        "UPDATE fly_users SET challenge_failures = 0 WHERE id = ?",
        vec![user.into()],
    )
    .await
    .map(drop)
}

/// TOTP 码按 step 单调推进消费，恢复码按行删除；两者都以受影响行数为准，同一个码只有一次能成功。
pub(super) async fn consume_code(
    db: &Db,
    user: i64,
    secret: &[u8],
    code: &str,
) -> Result<bool, AccountError> {
    let code = code.trim();
    if totp::is_totp_code(code) {
        let Some(step) = totp::matching_step(secret, code, db::now()) else {
            return Ok(false);
        };
        let advanced = db::execute(
            db,
            "UPDATE fly_users SET totp_last_step = ?1 WHERE id = ?2 AND totp_last_step < ?1",
            vec![step.into(), user.into()],
        )
        .await
        .map_err(unavailable)?;
        return Ok(advanced == 1);
    }
    if !totp::is_recovery_code(code) {
        return Ok(false);
    }
    let rows = db::all(
        db,
        "SELECT id, salt, code_hash FROM fly_recovery_codes WHERE user_id = ? AND pending = 0",
        vec![user.into()],
    )
    .await
    .map_err(unavailable)?;
    for row in rows {
        let id: i64 = row.try_get("", "id").map_err(unavailable)?;
        let salt: String = row.try_get("", "salt").map_err(unavailable)?;
        let stored: String = row.try_get("", "code_hash").map_err(unavailable)?;
        let salt = const_hex::decode(salt).map_err(|_| AccountError::Unavailable)?;
        let Some(digest) = totp::recovery_digest(&salt, code) else {
            return Ok(false);
        };
        if bool::from(digest.as_bytes().ct_eq(stored.as_bytes())) {
            let removed = db::execute(
                db,
                "DELETE FROM fly_recovery_codes WHERE id = ? AND pending = 0",
                vec![id.into()],
            )
            .await
            .map_err(unavailable)?;
            return Ok(removed == 1);
        }
    }
    Ok(false)
}

async fn reserved(db: &Db, bucket: &str, limit: i64) -> Result<(), AccountError> {
    if limits::reserve(db, bucket, limit)
        .await
        .map_err(unavailable)?
    {
        Ok(())
    } else {
        Err(AccountError::RateLimited)
    }
}

impl TenantAccounts {
    /// 先占来源额度，用户名不存在也占；账户存在时再占（账户, 来源）与账户额度。
    pub(super) async fn sign_in(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        limits::prune(&self.db).await.map_err(unavailable)?;
        let source_bucket = limits::source_bucket(source);
        reserved(&self.db, &source_bucket, MAX_SOURCE_FAILURES).await?;
        let row = db::one(&self.db, "SELECT id, password_hash, stamp, totp_secret IS NOT NULL AS totp FROM fly_users WHERE username = ?", vec![username.into()]).await.map_err(unavailable)?;
        let Some(row) = row else {
            self.passwords.verify(password, None).await?;
            return Err(AccountError::InvalidCredentials);
        };
        let id: i64 = row.try_get("", "id").map_err(unavailable)?;
        let hash: String = row.try_get("", "password_hash").map_err(unavailable)?;
        let stamp: String = row.try_get("", "stamp").map_err(unavailable)?;
        let totp: i64 = row.try_get("", "totp").map_err(unavailable)?;
        let pair_bucket = limits::pair_bucket(id, source);
        let account_bucket = limits::account_bucket(id);
        reserved(&self.db, &pair_bucket, MAX_PAIR_FAILURES).await?;
        reserved(&self.db, &account_bucket, MAX_ACCOUNT_FAILURES).await?;
        if !self.passwords.verify(password, Some(hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::reset(&self.db, &pair_bucket)
            .await
            .map_err(unavailable)?;
        limits::reset(&self.db, &account_bucket)
            .await
            .map_err(unavailable)?;
        limits::refund(&self.db, &source_bucket)
            .await
            .map_err(unavailable)?;
        let principal = AccountPrincipal {
            subject: id.to_string(),
            security_stamp: stamp,
        };
        Ok(if totp != 0 {
            AccountLogin::Challenge(AccountChallenge { principal })
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    pub(super) async fn second_factor(
        &self,
        challenge: &AccountChallenge,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        let principal = &challenge.principal;
        let user: i64 = principal
            .subject
            .parse()
            .map_err(|_| AccountError::Denied)?;
        let row = db::one(
            &self.db,
            "SELECT stamp, totp_secret FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?;
        let stamp: String = row.try_get("", "stamp").map_err(unavailable)?;
        let sealed: Option<String> = row.try_get("", "totp_secret").map_err(unavailable)?;
        if !bool::from(stamp.as_bytes().ct_eq(principal.security_stamp.as_bytes())) {
            return Err(AccountError::Denied);
        }
        let Some(sealed) = sealed else {
            return Err(AccountError::Denied);
        };
        if !reserve_challenge(&self.db, user, Some(&stamp))
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        let secret = self.open_secret(user, &sealed)?;
        if !consume_code(&self.db, user, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        release_challenge(&self.db, user)
            .await
            .map_err(unavailable)?;
        Ok(principal.clone())
    }

    /// 改密码与启停 TOTP 都要重新输入密码。已登录的会话自成一桶，同时计入账户总额度。
    pub(super) async fn confirm_password(
        &self,
        user: i64,
        password: &str,
    ) -> Result<(), AccountError> {
        let hash: String = db::one(
            &self.db,
            "SELECT password_hash FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?
        .ok_or(AccountError::Denied)?
        .try_get("", "password_hash")
        .map_err(unavailable)?;
        let reauth_bucket = limits::reauth_bucket(user);
        let account_bucket = limits::account_bucket(user);
        reserved(&self.db, &reauth_bucket, MAX_FAILURES).await?;
        reserved(&self.db, &account_bucket, MAX_ACCOUNT_FAILURES).await?;
        if !self.passwords.verify(password, Some(hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::reset(&self.db, &reauth_bucket)
            .await
            .map_err(unavailable)?;
        limits::reset(&self.db, &account_bucket)
            .await
            .map_err(unavailable)
    }
}
