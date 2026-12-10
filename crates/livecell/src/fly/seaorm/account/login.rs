use super::limits::{
    self, MAX_ACCOUNT_FAILURES, MAX_CHALLENGE_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES,
};
use super::tables::{
    decode_row, AccountTables, RecoveryCodeCol, RecoveryCodeRow, UserCol, UserRow,
};
use super::username::normalized;
use super::{now, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    AccountError, AccountLogin, AccountPrincipal, SecurityStamp, TotpEngine,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::net::IpAddr;

/// warn 按窗口合并，告警规则按这个计数判断满额是否持续。
const SATURATION_METRIC: &str = "kxed_fly_login_limit_saturation_total";

async fn reserved<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    bucket: &str,
    limit: i64,
) -> Result<(), AccountError> {
    if limits::reserve(db, tables, bucket, limit)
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
    tables: &AccountTables,
    id: i64,
    secret: &[u8],
    code: &str,
) -> Result<bool, AccountError> {
    let code = code.trim();
    if TotpEngine::is_totp_code(code) {
        let Some(step) = TotpEngine::verify_code(secret, code, now()) else {
            return Ok(false);
        };
        return advance_step(db, tables, id, step).await;
    }
    consume_recovery(db, tables, id, code).await
}

/// 只在已存 step 早于 `step` 时写入；并发提交同一个码时只有一条 UPDATE 改到行。
async fn advance_step<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
    step: i64,
) -> Result<bool, AccountError> {
    let mut update = Query::update();
    update
        .table(tables.users_iden())
        .value(UserCol::TotpLastStep, step)
        .and_where(Expr::col(UserCol::Id).eq(id))
        .and_where(Expr::col(UserCol::TotpLastStep).lt(step));
    let advanced = db.execute(&update).await.map_err(unavailable)?;
    Ok(advanced.rows_affected() == 1)
}

async fn consume_recovery<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
    code: &str,
) -> Result<bool, AccountError> {
    if !TotpEngine::is_recovery_code(code) {
        return Ok(false);
    }
    let query = Query::select()
        .columns([
            RecoveryCodeCol::Id,
            RecoveryCodeCol::UserId,
            RecoveryCodeCol::Salt,
            RecoveryCodeCol::CodeHash,
            RecoveryCodeCol::Pending,
        ])
        .from(tables.recovery_codes_iden())
        .and_where(Expr::col(RecoveryCodeCol::UserId).eq(id))
        .and_where(Expr::col(RecoveryCodeCol::Pending).eq(false))
        .to_owned();
    let rows: Vec<RecoveryCodeRow> = db
        .query_all(&query)
        .await
        .map_err(unavailable)?
        .into_iter()
        .map(decode_row)
        .collect::<Result<_, _>>()
        .map_err(unavailable)?;
    for row in rows {
        let salt = const_hex::decode(&row.salt).map_err(|_| AccountError::Unavailable)?;
        if TotpEngine::matches_recovery_code(&salt, &row.code_hash, code) {
            let mut delete = Query::delete();
            delete
                .from_table(tables.recovery_codes_iden())
                .and_where(Expr::col(RecoveryCodeCol::Id).eq(row.id))
                .and_where(Expr::col(RecoveryCodeCol::Pending).eq(false));
            let removed = db.execute(&delete).await.map_err(unavailable)?;
            return Ok(removed.rows_affected() == 1);
        }
    }
    Ok(false)
}

impl SeaOrmAccountService {
    /// 标识存在与否走同一串占额度与同成本校验，响应序列和耗时都不透露账户是否存在。
    pub(super) async fn sign_in(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        limits::prune(&self.db, &self.tables)
            .await
            .map_err(unavailable)?;
        let source_bucket = limits::source_bucket(source);
        reserved(&self.db, &self.tables, &source_bucket, MAX_SOURCE_FAILURES).await?;
        let username = normalized(identifier);
        let query = Query::select()
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .and_where(Expr::col(UserCol::Username).eq(username.as_str()))
            .to_owned();
        let found: Option<UserRow> = self
            .db
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .map(decode_row)
            .transpose()
            .map_err(unavailable)?;
        let pair_bucket = limits::pair_bucket(&username, source);
        let account_bucket = found.as_ref().map_or_else(
            || limits::unknown_account_bucket(&username),
            |found| limits::account_bucket(found.id),
        );
        reserved(&self.db, &self.tables, &pair_bucket, MAX_PAIR_FAILURES).await?;
        if !limits::reserve(
            &self.db,
            &self.tables,
            &account_bucket,
            MAX_ACCOUNT_FAILURES,
        )
        .await
        .map_err(unavailable)?
        {
            self.saturated(&account_bucket, &pair_bucket).await?;
        }
        let hash = found.as_ref().map(|found| found.password_hash.as_str());
        let verified = self.passwords.verify(password, hash).await?;
        let Some(found) = found.filter(|found| verified && !found.disabled) else {
            return Err(AccountError::InvalidCredentials);
        };
        if let Some(fresh) = self.passwords.upgrade(password, &found.password_hash).await {
            self.rehash(found.id, &found.password_hash, fresh).await;
        }
        limits::reset(&self.db, &self.tables, &pair_bucket)
            .await
            .map_err(unavailable)?;
        limits::reset(&self.db, &self.tables, &account_bucket)
            .await
            .map_err(unavailable)?;
        limits::refund(&self.db, &self.tables, &source_bucket)
            .await
            .map_err(unavailable)?;
        let principal = AccountPrincipal {
            subject: found.id.to_string(),
            security_stamp: found.stamp,
        };
        Ok(if found.totp_secret.is_some() {
            AccountLogin::Challenge(principal)
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    async fn saturated(&self, account_bucket: &str, pair_bucket: &str) -> Result<(), AccountError> {
        metrics::counter!(SATURATION_METRIC, "limit" => "account").increment(1);
        if let Some(suppressed) = self.account_saturated_warnings.admit() {
            tracing::warn!(
                target: "kxed::livecell",
                bucket = account_bucket,
                limit = MAX_ACCOUNT_FAILURES,
                suppressed,
                "account-wide login failures reached the limit; only first attempts per source are admitted"
            );
        }
        let attempts = limits::failures(&self.db, &self.tables, pair_bucket)
            .await
            .map_err(unavailable)?;
        if attempts > 1 {
            return Err(AccountError::RateLimited);
        }
        Ok(())
    }

    pub(super) async fn two_factor(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        let id: i64 = principal
            .subject
            .parse()
            .map_err(|_| AccountError::Denied)?;
        let found = self.user(id).await?;
        if found.disabled || !SecurityStamp::matches(&found.stamp, &principal.security_stamp) {
            return Err(AccountError::Denied);
        }
        let Some(sealed) = found.totp_secret else {
            return Err(AccountError::Denied);
        };
        if !limits::reserve_challenge(&self.db, &self.tables, id, Some(&found.stamp))
            .await
            .map_err(unavailable)?
        {
            metrics::counter!(SATURATION_METRIC, "limit" => "two_factor").increment(1);
            if let Some(suppressed) = self.challenge_saturated_warnings.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    user = id,
                    limit = MAX_CHALLENGE_FAILURES,
                    suppressed,
                    "two-factor failures reached the limit"
                );
            }
            return Err(AccountError::RateLimited);
        }
        let secret = self.open_secret(id, &sealed)?;
        if !consume_code(&self.db, &self.tables, id, &secret, code).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::release_challenge(&self.db, &self.tables, id)
            .await
            .map_err(unavailable)?;
        self.reseal_secret(id, &sealed).await;
        Ok(principal.clone())
    }

    async fn reseal_secret(&self, id: i64, sealed: &str) {
        let Some(fresh) = self.sealer.reseal(id, sealed) else {
            return;
        };
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::TotpSecret, fresh)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::TotpSecret).eq(sealed));
        if let Err(error) = self.db.execute(&update).await {
            let _ = unavailable(error);
        }
    }

    async fn rehash(&self, id: i64, stale: &str, fresh: String) {
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::PasswordHash, fresh)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::PasswordHash).eq(stale));
        if let Err(error) = self.db.execute(&update).await {
            let _ = unavailable(error);
        }
    }

    pub(super) async fn recheck_password(
        &self,
        id: i64,
        password: &str,
    ) -> Result<(), AccountError> {
        let hash = self.active_user(id).await?.password_hash;
        let reauth_bucket = limits::reauth_bucket(id);
        reserved(
            &self.db,
            &self.tables,
            &reauth_bucket,
            MAX_CHALLENGE_FAILURES,
        )
        .await?;
        if !self.passwords.verify(password, Some(&hash)).await? {
            return Err(AccountError::InvalidCredentials);
        }
        limits::reset(&self.db, &self.tables, &reauth_bucket)
            .await
            .map_err(unavailable)
    }
}
