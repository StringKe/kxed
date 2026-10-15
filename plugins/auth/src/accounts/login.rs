use super::entity::users;
use super::{new_stamp, unavailable, user_id, SeaOrmAccounts};
use crate::stateful::store::db_error_cause;
use crate::{AuthPrincipal, PasswordCheck};
use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_plugin_security::RateQuota;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, Set, SqlErr};
use std::time::Duration;

/// 注册、改密与运维重置接受的最短密码，与 Fly 的 `SeaOrmAccountService` 相同。
pub const MIN_PASSWORD_CHARS: usize = 12;

/// 用户名列的长度上限。
const MAX_USERNAME_CHARS: usize = 191;

/// 按 guard 加规整后的用户名计的登录额度：60 秒内 5 次，与 Laravel Fortify 的登录限流相同；成功即清零，满额 429 `rate_limited`。
/// 用户名不存在同样计数；额度按时间补回，不做整账户硬锁。
pub const LOGIN_QUOTA: RateQuota = RateQuota::per("auth-login", 5, Duration::from_secs(60), 5);

/// [`SeaOrmAccounts::login`] 的结论，两支的 principal 都带账户当前的安全戳。
pub enum AccountLogin {
    /// 直接签发：`ctx.auth_sessions()?.issue_token(principal, ..)`。
    Authenticated(AuthPrincipal),
    /// 账户启用了 TOTP：交给 `ctx.two_factor_login()?.challenge(&principal)`，第二步验过才签发。
    Challenge(AuthPrincipal),
}

/// 首尾空白去掉后按 Unicode 小写存储与比较：`Alice` 与 `alice` 是同一个账户，结论不随数据库的排序规则变化。
pub(crate) fn normalized(username: &str) -> String {
    username.trim().to_lowercase()
}

impl SeaOrmAccounts {
    /// 用户名规整后为空、超过 191 个字符或含控制字符时 422 `username_invalid`，已被占用 409 `username_taken`；
    /// 密码短于 [`MIN_PASSWORD_CHARS`] 422 `password_too_short`。返回新账户的 principal，可直接签发 token。
    pub async fn register(
        &self,
        username: &str,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        let username = normalized(username);
        if username.is_empty()
            || username.chars().count() > MAX_USERNAME_CHARS
            || username.chars().any(char::is_control)
        {
            return Err(AppErr::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "username is empty, too long or contains control characters",
            )
            .with_code("username_invalid"));
        }
        long_enough(&password)?;
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let row = users::ActiveModel {
            username: Set(username),
            password_hash: Set(hash),
            security_stamp: Set(stamp.clone()),
            disabled: Set(false),
            totp_secret: Set(None),
            totp_last_step: Set(0),
            ..Default::default()
        };
        let inserted = users::Entity::insert(row)
            .exec(self.db())
            .await
            .map_err(taken_or_unavailable)?;
        Ok(AuthPrincipal::new(inserted.last_insert_id.to_string()).with_security_stamp(stamp))
    }

    /// 先按 [`LOGIN_QUOTA`] 计一次额度；用户名不存在、密码不符与账户已停用都是 401 `invalid_credentials`，
    /// 账户不存在时照样做一次同成本的 Argon2id 运算。存储哈希的参数过时时以旧哈希为条件写回新哈希，写回失败只记 warn。
    pub async fn login(
        &self,
        username: &str,
        password: SecretString,
    ) -> Result<AccountLogin, AppErr> {
        let username = normalized(username);
        let limit_key = format!("{}:{username}", self.guard);
        self.limiter.check(&LOGIN_QUOTA, &limit_key).await?;
        let found = self.find_by_username(&username).await?;
        let stored = found.as_ref().map(|user| user.password_hash.clone());
        let check = self.passwords.verify_and_upgrade(password, stored).await?;
        let Some(user) = found.filter(|user| check.is_valid() && !user.disabled) else {
            return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
                .with_code("invalid_credentials"));
        };
        if let PasswordCheck::Rehashed(hash) = check {
            let upgraded = users::Entity::update_many()
                .col_expr(users::Column::PasswordHash, Expr::val(hash))
                .filter(users::Column::Id.eq(user.id))
                .filter(users::Column::PasswordHash.eq(user.password_hash.as_str()))
                .exec(self.db())
                .await;
            if let Err(error) = upgraded {
                tracing::warn!(cause = %db_error_cause(&error), "password hash upgrade is deferred to the next login");
            }
        }
        // 密码已验过：清零失败时额度照常按时间补回，这次登录仍然成立。
        if let Err(error) = self.limiter.clear(&LOGIN_QUOTA, &limit_key).await {
            tracing::warn!(%error, "login failure count was not cleared");
        }
        let principal =
            AuthPrincipal::new(user.id.to_string()).with_security_stamp(user.security_stamp);
        Ok(if user.totp_secret.is_some() {
            AccountLogin::Challenge(principal)
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    /// 换哈希的同时换安全戳：这个账户签出的全部 token 与 session 随即失效，返回带新戳的 principal 供重新签发。
    /// 账户不存在 401；密码短于 [`MIN_PASSWORD_CHARS`] 422 `password_too_short`。
    pub async fn change_password(
        &self,
        subject: &str,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        long_enough(&password)?;
        let id = user_id(subject).ok_or_else(AppErr::unauthorized)?;
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let changed = users::Entity::update_many()
            .col_expr(users::Column::PasswordHash, Expr::val(hash))
            .col_expr(users::Column::SecurityStamp, Expr::val(stamp.clone()))
            .filter(users::Column::Id.eq(id))
            .exec(self.db())
            .await
            .map_err(unavailable)?;
        if changed.rows_affected != 1 {
            return Err(AppErr::unauthorized());
        }
        Ok(AuthPrincipal::new(subject).with_security_stamp(stamp))
    }
}

fn long_enough(password: &SecretString) -> Result<(), AppErr> {
    if password.expose_secret().chars().count() < MIN_PASSWORD_CHARS {
        return Err(AppErr::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("password must have at least {MIN_PASSWORD_CHARS} characters"),
        )
        .with_code("password_too_short"));
    }
    Ok(())
}

/// 账户表只有用户名一个唯一键，冲突说明用户名已被占用；其余错误按存储不可用处理。
fn taken_or_unavailable(error: DbErr) -> AppErr {
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        AppErr::new(StatusCode::CONFLICT, "username is already taken").with_code("username_taken")
    } else {
        unavailable(error).into()
    }
}
