use super::limits::{
    self, MAX_ACCOUNT_FAILURES, MAX_CHALLENGE_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES,
};
use super::tables::{recovery_code, user};
use super::username::normalized;
use super::{codes, now, unavailable, SeaOrmAccountService};
use crate::account::{AccountChallenge, AccountError, AccountLogin, AccountPrincipal};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter};
use std::net::IpAddr;
use subtle::ConstantTimeEq;

/// warn 按窗口合并，告警规则按这个计数判断满额是否持续。
const SATURATED_METRIC: &str = "kxed_fly_login_limit_saturated_total";

async fn reserved<C: ConnectionTrait>(
    db: &C,
    bucket: &str,
    limit: i64,
) -> Result<(), AccountError> {
    if limits::reserve(db, bucket, limit)
        .await
        .map_err(unavailable)?
    {
        Ok(())
    } else {
        Err(AccountError::RateLimited)
    }
}

/// TOTP 码按 step 单调推进消费，恢复码按行删除；两者都以受影响行数为准，同一个码只有一次能成功。
pub(super) async fn consume_code<C: ConnectionTrait>(
    db: &C,
    id: i64,
    secret: &[u8],
    code: &str,
) -> Result<bool, AccountError> {
    let code = code.trim();
    if codes::is_totp_code(code) {
        let Some(step) = codes::matching_step(secret, code, now()) else {
            return Ok(false);
        };
        return advance_step(db, id, step).await;
    }
    consume_recovery(db, id, code).await
}

/// 只在已存 step 早于 `step` 时写入；并发提交同一个码时只有一条 UPDATE 改到行。
pub(super) async fn advance_step<C: ConnectionTrait>(
    db: &C,
    id: i64,
    step: i64,
) -> Result<bool, AccountError> {
    let advanced = user::Entity::update_many()
        .col_expr(user::Column::TotpLastStep, step.into())
        .filter(user::Column::Id.eq(id))
        .filter(user::Column::TotpLastStep.lt(step))
        .exec(db)
        .await
        .map_err(unavailable)?;
    Ok(advanced.rows_affected == 1)
}

pub(super) async fn consume_recovery<C: ConnectionTrait>(
    db: &C,
    id: i64,
    code: &str,
) -> Result<bool, AccountError> {
    if !codes::is_recovery_code(code) {
        return Ok(false);
    }
    let rows = recovery_code::Entity::find()
        .filter(recovery_code::Column::UserId.eq(id))
        .filter(recovery_code::Column::Pending.eq(false))
        .all(db)
        .await
        .map_err(unavailable)?;
    for row in rows {
        let salt = const_hex::decode(&row.salt).map_err(|_| AccountError::Unavailable)?;
        let Some(digest) = codes::recovery_digest(&salt, code) else {
            return Ok(false);
        };
        if bool::from(digest.as_bytes().ct_eq(row.code_hash.as_bytes())) {
            let removed = recovery_code::Entity::delete_many()
                .filter(recovery_code::Column::Id.eq(row.id))
                .filter(recovery_code::Column::Pending.eq(false))
                .exec(db)
                .await
                .map_err(unavailable)?;
            return Ok(removed.rows_affected == 1);
        }
    }
    Ok(false)
}

impl SeaOrmAccountService {
    /// 用户名存在与否走同一串占额度与同成本校验，响应序列和耗时都不透露账户是否存在。
    pub(super) async fn sign_in(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        limits::prune(&self.db).await.map_err(unavailable)?;
        let source_bucket = limits::source_bucket(source);
        reserved(&self.db, &source_bucket, MAX_SOURCE_FAILURES).await?;
        let username = normalized(username);
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(username.as_str()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        let pair_bucket = limits::pair_bucket(&username, source);
        let account_bucket = found.as_ref().map_or_else(
            || limits::unknown_account_bucket(&username),
            |found| limits::account_bucket(found.id),
        );
        reserved(&self.db, &pair_bucket, MAX_PAIR_FAILURES).await?;
        if !limits::reserve(&self.db, &account_bucket, MAX_ACCOUNT_FAILURES)
            .await
            .map_err(unavailable)?
        {
            self.saturated(&account_bucket, &pair_bucket).await?;
        }
        let hash = found.as_ref().map(|found| found.password_hash.clone());
        let verified = self.passwords.verify(password, hash).await?;
        let Some(found) = found.filter(|_| verified) else {
            return Err(AccountError::InvalidCredentials);
        };
        // 密码正确才透露停用；预占的失败额度不退，停用账户的密码照样只能在限额内尝试。
        if found.disabled {
            return Err(AccountError::Denied);
        }
        if let Some(fresh) = self.passwords.upgrade(password, &found.password_hash).await {
            self.rehash(found.id, &found.password_hash, fresh).await;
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
            subject: found.id.to_string(),
            security_stamp: found.stamp,
        };
        Ok(if found.totp_secret.is_some() {
            AccountLogin::Challenge(AccountChallenge { principal })
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    /// 账户额度已满：硬锁只落在已经对这个账户失败过的来源上，本窗口内第一次来的来源仍可尝试一次。
    /// 分散来源的攻击因此每个来源只剩一次猜测，却锁不住在别处输入正确密码的真实用户。
    async fn saturated(&self, account_bucket: &str, pair_bucket: &str) -> Result<(), AccountError> {
        metrics::counter!(SATURATED_METRIC, "limit" => "account").increment(1);
        if let Some(suppressed) = self.account_saturated_warnings.admit() {
            tracing::warn!(
                bucket = account_bucket,
                limit = MAX_ACCOUNT_FAILURES,
                suppressed,
                "account-wide login failures reached the limit; only first attempts per source are admitted"
            );
        }
        let attempts = limits::failures(&self.db, pair_bucket)
            .await
            .map_err(unavailable)?;
        if attempts > 1 {
            return Err(AccountError::RateLimited);
        }
        Ok(())
    }

    pub(super) async fn second_factor(
        &self,
        challenge: &AccountChallenge,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        let principal = &challenge.principal;
        let id: i64 = principal
            .subject
            .parse()
            .map_err(|_| AccountError::Denied)?;
        let found = self.user(id).await?;
        if !bool::from(
            found
                .stamp
                .as_bytes()
                .ct_eq(principal.security_stamp.as_bytes()),
        ) {
            return Err(AccountError::Denied);
        }
        let Some(sealed) = found.totp_secret else {
            return Err(AccountError::Denied);
        };
        if !limits::reserve_challenge(&self.db, id, Some(&found.stamp))
            .await
            .map_err(unavailable)?
        {
            metrics::counter!(SATURATED_METRIC, "limit" => "second_factor").increment(1);
            if let Some(suppressed) = self.challenge_saturated_warnings.admit() {
                tracing::warn!(
                    user = id,
                    limit = MAX_CHALLENGE_FAILURES,
                    suppressed,
                    "second-factor failures reached the limit"
                );
            }
            return Err(AccountError::RateLimited);
        }
        let secret = self.open_secret(id, &sealed)?;
        if !consume_code(&self.db, id, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::release_challenge(&self.db, id)
            .await
            .map_err(unavailable)?;
        self.reseal_secret(id, &sealed).await;
        Ok(principal.clone())
    }

    /// 旧密钥加密的 TOTP 密钥在本人通过校验时换成当前密钥加密；只在库里仍是这份旧密文时写回，
    /// 并发的重新绑定不被覆盖。写回失败不影响这次登录，下次通过时再写。
    async fn reseal_secret(&self, id: i64, sealed: &str) {
        let Some(fresh) = self.totp_key.reseal(id, sealed) else {
            return;
        };
        let written = user::Entity::update_many()
            .col_expr(user::Column::TotpSecret, Expr::val(fresh))
            .filter(user::Column::Id.eq(id))
            .filter(user::Column::TotpSecret.eq(sealed))
            .exec(&self.db)
            .await;
        if let Err(error) = written {
            let _ = unavailable(error);
        }
    }

    /// 以旧哈希为条件写回新参数的哈希，登录期间改过的密码不被覆盖；密码没变，安全戳不换。写回失败下次登录再写。
    async fn rehash(&self, id: i64, stale: &str, fresh: String) {
        let written = user::Entity::update_many()
            .col_expr(user::Column::PasswordHash, Expr::val(fresh))
            .filter(user::Column::Id.eq(id))
            .filter(user::Column::PasswordHash.eq(stale))
            .exec(&self.db)
            .await;
        if let Err(error) = written {
            let _ = unavailable(error);
        }
    }

    /// 改密码与启停 TOTP 都要重新输入密码。只占已登录会话自己的复核桶：账户总额度可以被分散来源撞满，
    /// 计入它会让外人连带锁住已登录用户的改密码与 TOTP 操作。
    pub(super) async fn confirm_password(
        &self,
        id: i64,
        password: &str,
    ) -> Result<(), AccountError> {
        let hash = self.user(id).await?.password_hash;
        let reauth_bucket = limits::reauth_bucket(id);
        reserved(&self.db, &reauth_bucket, MAX_CHALLENGE_FAILURES).await?;
        if !self.passwords.verify(password, Some(hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::reset(&self.db, &reauth_bucket)
            .await
            .map_err(unavailable)
    }
}
