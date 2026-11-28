use super::entity::users;
use super::limits::{ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA};
use super::{new_stamp, unavailable, SeaOrmAccounts};
use crate::auth::stateful::store::db_error_cause;
use crate::auth::{
    AuthError, AuthPrincipal, AuthSessions, LoginStep, PasswordCheck, RecentAuth, TwoFactorLogin,
};
use kxed_core::{AppErr, ExposeSecret, Identity, SecretString, StatusCode};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, Set, SqlErr};
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;

/// 注册、改密与运维重置接受的最短密码，与 Fly 的 `SeaOrmAccountService` 相同。
pub const MIN_PASSWORD_CHARS: usize = 12;

/// 用户名列的长度上限。
const MAX_USERNAME_CHARS: usize = 191;

/// NFKC 规整后转小写并去除首尾空白（`Alice` 与全角 `Ａlice` 均规整为 `alice`，重音字母如 `josé` 与 `jose` 保持区分）；MySQL 账户表采用 `utf8mb4_bin`，各后端比较语义一致。
pub(crate) fn normalized(username: &str) -> String {
    let folded: String = username.nfkc().collect::<String>().to_lowercase();
    folded.trim().to_owned()
}

impl SeaOrmAccounts {
    /// 注册新账户并返回可直接签发凭据的 [`AuthPrincipal`]：用户名规整后为空、超过 191 个字符或含控制字符、双向控制符及不可见字符（Unicode `Default_Ignorable_Code_Point`）时返回 422 `invalid_username`，重名返回 409 `username_taken`，密码短于 [`MIN_PASSWORD_CHARS`] 返回 422 `password_too_short`。
    pub async fn register(
        &self,
        username: &str,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        let username = normalized(username);
        if username.is_empty()
            || username.chars().count() > MAX_USERNAME_CHARS
            || username.chars().any(|ch| ch.is_control() || invisible(ch))
        {
            return Err(AppErr::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "username is empty, too long or contains control or invisible characters",
            )
            .with_code("invalid_username"));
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
        let insert = users::Entity::insert(row).exec(self.db());
        let inserted = self
            .bounded(async { insert.await.map_err(taken_or_unavailable) })
            .await?;
        Ok(AuthPrincipal::new(inserted.last_insert_id.to_string()).with_security_stamp(stamp))
    }

    /// 按请求来源（IPv6 取 /64）校验配额并验证密码：查库前先扣 [`SOURCE_QUOTA`](super::SOURCE_QUOTA)（60 秒内满 20 次未成功返回 429，成功则退回），已存在用户名计入 [`LOGIN_QUOTA`] 与 [`ACCOUNT_LOGIN_QUOTA`]，未知用户名计入来源共用配额。
    /// 用户名不存在、密码错误与账户停用均执行等成本 Argon2id 运算并返回 401 `invalid_credentials`（401 与 429 均派发 `AuthEvent`）；哈希参数低于当前配置时按原存储哈希条件写回新哈希，启用 TOTP 的账户返回 [`LoginStep::Challenge`] 交 [`Self::verify`] 完成第二步。
    pub async fn login(&self, username: &str, password: SecretString) -> Result<LoginStep, AppErr> {
        let mut subject = None;
        let result = self.attempt(username, password, &mut subject).await;
        if let Err(error) = &result {
            let events = &self.sessions.events;
            events.rejected(self.sessions.guard(), error, subject.as_deref());
        }
        result
    }

    async fn attempt(
        &self,
        username: &str,
        password: SecretString,
        subject: &mut Option<String>,
    ) -> Result<LoginStep, AppErr> {
        let source = self.admit_source().await?;
        let found = self.find_by_username(username).await?;
        *subject = found.as_ref().map(|user| user.id.to_string());
        let (name, account) = match &found {
            Some(user) => (
                self.admit_name(&user.username).await?,
                self.admit_account(user.id).await?,
            ),
            None => {
                self.admit_unknown().await?;
                (String::new(), String::new())
            }
        };
        let stored = found.as_ref().map(|user| user.password_hash.clone());
        let check = self.passwords.verify_and_upgrade(password, stored).await?;
        let Some(user) = found.filter(|user| check.is_valid() && !user.disabled) else {
            return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
                .with_code("invalid_credentials"));
        };
        if let PasswordCheck::Rehashed(hash) = check {
            let upgrade = users::Entity::update_many()
                .col_expr(users::Column::PasswordHash, Expr::val(hash))
                .filter(users::Column::Id.eq(user.id))
                .filter(users::Column::PasswordHash.eq(user.password_hash.as_str()))
                .exec(self.db());
            match self
                .bounded(async { Ok::<_, AuthError>(upgrade.await) })
                .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::warn!(error = %db_error_cause(&error), "password hash upgrade is deferred to the next login");
                }
                Err(_) => tracing::warn!(
                    "password hash upgrade timed out and is deferred to the next login"
                ),
            }
        }
        let keys = [
            (&LOGIN_QUOTA, name.as_str()),
            (&ACCOUNT_LOGIN_QUOTA, account.as_str()),
        ];
        self.forgive(&source, keys).await;
        let principal =
            AuthPrincipal::new(user.id.to_string()).with_security_stamp(user.security_stamp);
        Ok(if user.totp_secret.is_some() {
            LoginStep::Challenge(self.two_factor_login().challenge(&principal)?)
        } else {
            LoginStep::Authenticated(principal)
        })
    }

    /// 第二步：校验 [`Self::login`] 给出的 challenge 与 TOTP 码或恢复码，验过才交出要签发的 principal；错误同 `PendingLogin::verify`。
    pub async fn verify(&self, challenge: &str, code: &str) -> Result<AuthPrincipal, AppErr> {
        let pending = self.two_factor_login().open(challenge)?;
        pending.verify(self, code).await
    }

    /// 账户所属的缺省 guard 的签发与撤销，与 `ctx.auth_sessions()?` 是同一个句柄。
    pub fn auth_sessions(&self) -> Arc<AuthSessions> {
        self.sessions.clone()
    }

    /// 与 `ctx.two_factor_login()?` 同一个用途与失败计数。
    fn two_factor_login(&self) -> TwoFactorLogin {
        TwoFactorLogin::bound(
            self.signer.clone(),
            self.sessions.guard(),
            self.limiter.clone(),
        )
        .observed(&self.sessions.events)
    }

    /// 当前登录者修改密码：同步轮换密码哈希与安全戳使该账户全部已签发令牌与会话失效，并返回携带新安全戳的 [`AuthPrincipal`] 供重新签发；账户不存在、已停用或属于其他 `guard` 时返回 401，密码短于 [`MIN_PASSWORD_CHARS`] 返回 422 `password_too_short`。
    pub async fn change_password(
        &self,
        identity: impl AsRef<Identity>,
        password: SecretString,
    ) -> Result<AuthPrincipal, AppErr> {
        let user = self.current(identity.as_ref()).await?;
        long_enough(&password)?;
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let change = users::Entity::update_many()
            .col_expr(users::Column::PasswordHash, Expr::val(hash))
            .col_expr(users::Column::SecurityStamp, Expr::val(stamp.clone()))
            .filter(users::Column::Id.eq(user.id))
            .filter(users::Column::Disabled.eq(false))
            .exec(self.db());
        let changed = self
            .bounded(async { change.await.map_err(unavailable) })
            .await?;
        if changed.rows_affected != 1 {
            return Err(AppErr::unauthorized());
        }
        Ok(AuthPrincipal::new(user.id.to_string()).with_security_stamp(stamp))
    }

    /// 运维与 seeder 按账户 ID 直接设置新密码（无需核对当前密码，`auth user password` 经此写入）；账户不存在时返回 `None`，其余语义同 [`Self::change_password`]。
    pub async fn set_password(
        &self,
        id: i64,
        password: SecretString,
    ) -> Result<Option<AuthPrincipal>, AppErr> {
        long_enough(&password)?;
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let change = users::Entity::update_many()
            .col_expr(users::Column::PasswordHash, Expr::val(hash))
            .col_expr(users::Column::SecurityStamp, Expr::val(stamp.clone()))
            .filter(users::Column::Id.eq(id))
            .exec(self.db());
        let changed = self
            .bounded(async { change.await.map_err(unavailable) })
            .await?;
        if changed.rows_affected != 1 {
            return Ok(None);
        }
        Ok(Some(
            AuthPrincipal::new(id.to_string()).with_security_stamp(stamp),
        ))
    }

    /// 核对当前登录者的密码并签发近期确认令牌：账户已删除、已停用或属于其他 `guard` 时返回 401，其余错误码与配额同 [`RecentAuth::confirm`]。
    pub async fn confirm_password(
        &self,
        identity: impl AsRef<Identity>,
        password: SecretString,
    ) -> Result<String, AppErr> {
        let identity = identity.as_ref();
        let user = self.current(identity).await?;
        RecentAuth::new(
            self.signer.clone(),
            self.limiter.clone(),
            self.passwords.clone(),
        )
        .confirm(identity, password, user.password_hash)
        .await
    }
}

/// 拒绝双向控制符与零宽等不可见字符（集合与 `plugins/livecell/fly/src/account/invisible.txt` 逐码位对齐），防止视觉同形欺骗。
fn invisible(ch: char) -> bool {
    matches!(ch,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFF8}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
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

#[cfg(test)]
mod invisible_tests {
    use super::invisible;

    #[test]
    fn invisible_characters_match_the_list_shared_with_fly() {
        let list = include_str!("../../../../livecell/src/fly/account/invisible.txt");
        let listed: Vec<std::ops::RangeInclusive<u32>> = list
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (start, end) = line.split_once("..").unwrap_or((line, line));
                let hex = |value: &str| u32::from_str_radix(value, 16).unwrap();
                hex(start)..=hex(end)
            })
            .collect();
        for code in 0..=0x10FFFF_u32 {
            if let Some(ch) = char::from_u32(code) {
                let expected = listed.iter().any(|range| range.contains(&code));
                assert_eq!(invisible(ch), expected, "U+{code:04X}");
            }
        }
    }
}
