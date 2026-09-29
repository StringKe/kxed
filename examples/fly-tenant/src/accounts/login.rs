use super::{unavailable, TenantAccounts, FAILURE_WINDOW_SECONDS, MAX_FAILURES};
use crate::db::{self, Db};
use crate::totp;
use kxed::plugins::auth::sea_orm::DbErr;
use kxed::plugins::livecell::fly::account::{
    AccountChallenge, AccountError, AccountLogin, AccountPrincipal,
};
use subtle::ConstantTimeEq;

#[derive(Clone, Copy)]
pub(super) enum Counter {
    Login,
    Challenge,
}

impl Counter {
    fn columns(self) -> (&'static str, &'static str) {
        match self {
            Self::Login => ("login_failures", "login_window"),
            Self::Challenge => ("challenge_failures", "challenge_window"),
        }
    }
}

/// 校验前先占一次尝试额度：占不到就是限流。先占后验，多个进程并发猜同一账户也不会越过上限。
pub(super) async fn reserve(
    db: &Db,
    counter: Counter,
    user: i64,
    stamp: Option<&str>,
) -> Result<bool, DbErr> {
    let (failures, window) = counter.columns();
    let stamp_condition = if stamp.is_some() {
        " AND stamp = ?5"
    } else {
        ""
    };
    let sql = format!(
        "UPDATE fly_users SET {failures} = CASE WHEN {window} + ?2 <= ?1 THEN 1 ELSE {failures} + 1 END, \
         {window} = CASE WHEN {window} + ?2 <= ?1 THEN ?1 ELSE {window} END \
         WHERE id = ?3 AND ({failures} < ?4 OR {window} + ?2 <= ?1){stamp_condition}"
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

pub(super) async fn release(db: &Db, counter: Counter, user: i64) -> Result<(), DbErr> {
    let (failures, _) = counter.columns();
    db::execute(
        db,
        &format!("UPDATE fly_users SET {failures} = 0 WHERE id = ?"),
        vec![user.into()],
    )
    .await
    .map(drop)
}

/// TOTP 码按 step 单调推进消费，恢复码按摘要删除；两者都以受影响行数为准，同一个码只有一次能成功。
pub(super) async fn consume_code(
    db: &Db,
    user: i64,
    secret: &str,
    code: &str,
) -> Result<bool, AccountError> {
    let code = code.trim();
    if totp::is_totp_code(code) {
        let secret = const_hex::decode(secret).map_err(|_| AccountError::Unavailable)?;
        let Some(step) = totp::matching_step(&secret, code, db::now()) else {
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
    let removed = db::execute(
        db,
        "DELETE FROM fly_recovery_codes WHERE user_id = ? AND code_hash = ? AND pending = 0",
        vec![user.into(), totp::recovery_digest(code).into()],
    )
    .await
    .map_err(unavailable)?;
    Ok(removed == 1)
}

impl TenantAccounts {
    pub(super) async fn sign_in(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AccountLogin, AccountError> {
        let row = db::one(&self.db, "SELECT id, password_hash, stamp, totp_secret IS NOT NULL AS totp FROM fly_users WHERE username = ?", vec![username.into()]).await.map_err(unavailable)?;
        let Some(row) = row else {
            self.passwords.verify(password, None).await?;
            return Err(AccountError::InvalidCredentials);
        };
        let id: i64 = row.try_get("", "id").map_err(unavailable)?;
        let hash: String = row.try_get("", "password_hash").map_err(unavailable)?;
        let stamp: String = row.try_get("", "stamp").map_err(unavailable)?;
        let totp: i64 = row.try_get("", "totp").map_err(unavailable)?;
        if !reserve(&self.db, Counter::Login, id, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        if !self.passwords.verify(password, Some(hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        release(&self.db, Counter::Login, id)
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
        let secret: Option<String> = row.try_get("", "totp_secret").map_err(unavailable)?;
        if !bool::from(stamp.as_bytes().ct_eq(principal.security_stamp.as_bytes())) {
            return Err(AccountError::Denied);
        }
        let Some(secret) = secret else {
            return Err(AccountError::Denied);
        };
        if !reserve(&self.db, Counter::Challenge, user, Some(&stamp))
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        if !consume_code(&self.db, user, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        release(&self.db, Counter::Challenge, user)
            .await
            .map_err(unavailable)?;
        Ok(principal.clone())
    }

    /// 改密码与启停 TOTP 都要重新输入密码，这些入口与登录共用同一份失败计数。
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
        if !reserve(&self.db, Counter::Login, user, None)
            .await
            .map_err(unavailable)?
        {
            return Err(AccountError::RateLimited);
        }
        if !self.passwords.verify(password, Some(hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        release(&self.db, Counter::Login, user)
            .await
            .map_err(unavailable)
    }
}
