use super::entity::users;
use super::{new_stamp, unavailable, user_id, SeaOrmAccounts};
use crate::stateful::store::db_error_cause;
use crate::{AuthError, AuthPrincipal, PasswordCheck, PasswordVerifier};
use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, Set, SqlErr};

/// 注册与改密接受的最短密码，与 Laravel `Password::defaults()` 相同。
pub const MIN_PASSWORD_CHARS: usize = 8;

/// 用户名列的长度上限。
const MAX_USERNAME_CHARS: usize = 191;

/// [`SeaOrmAccounts::login`] 的结论，两支的 principal 都带账户当前的安全戳。
pub enum AccountLogin {
    /// 直接签发：`ctx.auth_sessions()?.issue_token(principal, ..)`。
    Authenticated(AuthPrincipal),
    /// 账户启用了 TOTP：交给 `ctx.two_factor_login()?.challenge(&principal)`，第二步验过才签发。
    TwoFactor(AuthPrincipal),
}

impl SeaOrmAccounts {
    /// 用户名首尾空白去掉后为空、超过 191 个字符或含控制字符时 422 `username_invalid`，已被占用 409 `username_taken`；
    /// 密码短于 [`MIN_PASSWORD_CHARS`] 422 `password_too_short`。返回新账户的 principal，可直接签发 token。
    pub async fn register(
        &self,
        passwords: &PasswordVerifier,
        username: &str,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        let username = username.trim();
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
        let hash = passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let row = users::ActiveModel {
            username: Set(username.to_owned()),
            password_hash: Set(hash),
            security_stamp: Set(stamp.clone()),
            disabled: Set(false),
            totp_secret: Set(None),
            totp_last_step: Set(0),
            ..Default::default()
        };
        let inserted = users::Entity::insert(row)
            .exec(&self.db)
            .await
            .map_err(taken_or_unavailable)?;
        Ok(AuthPrincipal::new(inserted.last_insert_id.to_string()).with_security_stamp(stamp))
    }

    /// 用户名不存在、密码不符与账户已停用都是 401 `invalid_credentials`，账户不存在时照样做一次同成本的 Argon2id 运算。
    /// 存储哈希的参数过时时以旧哈希为条件写回新哈希，写回失败只记 warn，这次登录照常成立。
    pub async fn login(
        &self,
        passwords: &PasswordVerifier,
        username: &str,
        password: SecretString,
    ) -> Result<AccountLogin, AppErr> {
        let found = users::Entity::find()
            .filter(users::Column::Username.eq(username.trim()))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        let stored = found.as_ref().map(|user| user.password_hash.clone());
        let check = passwords.verify_and_upgrade(password, stored).await?;
        let Some(user) = found.filter(|user| check.is_valid() && !user.disabled) else {
            return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
                .with_code("invalid_credentials"));
        };
        if let PasswordCheck::Rehashed(hash) = check {
            let upgraded = users::Entity::update_many()
                .col_expr(users::Column::PasswordHash, Expr::val(hash))
                .filter(users::Column::Id.eq(user.id))
                .filter(users::Column::PasswordHash.eq(user.password_hash.as_str()))
                .exec(&self.db)
                .await;
            if let Err(error) = upgraded {
                tracing::warn!(cause = %db_error_cause(&error), "password hash upgrade is deferred to the next login");
            }
        }
        let principal =
            AuthPrincipal::new(user.id.to_string()).with_security_stamp(user.security_stamp);
        Ok(if user.totp_secret.is_some() {
            AccountLogin::TwoFactor(principal)
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    /// 换哈希的同时换安全戳：这个账户签出的全部 token 与 session 随即失效，返回带新戳的 principal 供重新签发。
    /// 账户不存在 401；密码短于 [`MIN_PASSWORD_CHARS`] 422 `password_too_short`。
    pub async fn change_password(
        &self,
        passwords: &PasswordVerifier,
        subject: &str,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        long_enough(&password)?;
        let id = user_id(subject).ok_or_else(AppErr::unauthorized)?;
        let hash = passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let changed = users::Entity::update_many()
            .col_expr(users::Column::PasswordHash, Expr::val(hash))
            .col_expr(users::Column::SecurityStamp, Expr::val(stamp.clone()))
            .filter(users::Column::Id.eq(id))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        if changed.rows_affected != 1 {
            return Err(AppErr::unauthorized());
        }
        Ok(AuthPrincipal::new(subject).with_security_stamp(stamp))
    }

    /// 停用与恢复都换安全戳，已签出的 token 在下一次认证时失效，停用期间登录 401；账户不存在返回 `false`。
    pub async fn set_disabled(&self, subject: &str, disabled: bool) -> Result<bool, AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(false);
        };
        let updated = users::Entity::update_many()
            .col_expr(users::Column::Disabled, Expr::val(disabled))
            .col_expr(users::Column::SecurityStamp, Expr::val(new_stamp()?))
            .filter(users::Column::Id.eq(id))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(updated.rows_affected == 1)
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
