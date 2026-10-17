//! 命令与 handler 用的账户管理面：`FlyAccounts::admin()` 返回 [`FlyAdmin`]，它的失败已经是带状态码的 `AppErr`。
//! `AccountError` 属于不依赖 kxed-core 的 Fly，两个 crate 之间写不出 `From`，所以转换放在这一层的方法里。

use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell_fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountAdminRef, AccountError, AccountRecord,
    AccountTenant, NewAccount, TotpRekey, MAX_ACCOUNT_NAME_CHARS,
};

/// 用户名已被占用时 `AppErr` 的 code，并发开户的调用方据此改为取已有账户。
/// 与 auth `with_accounts()` 同一种失败用 auth 的 code，管两套账户表的脚本按一个 code 判断；只有 Fly 有的失败带 `fly_` 前缀，
/// 名字规则还管显示名、租户与角色，不同于 auth 的 `invalid_username`。
pub const USERNAME_TAKEN_CODE: &str = "username_taken";
const PASSWORD_TOO_SHORT_CODE: &str = "password_too_short";
const INVALID_NAME_CODE: &str = "fly_invalid_name";
/// 账户存在但不是租户成员的 404，与账户不存在的 404 靠它区分。
pub(super) const MEMBER_NOT_FOUND_CODE: &str = "fly_member_not_found";
const ACCOUNT_REFERENCED_CODE: &str = "account_referenced";
const WRONG_DATABASE_CODE: &str = "account_transaction_database_mismatch";
#[cfg(feature = "fly-seaorm")]
const SERVICE_MISMATCH_CODE: &str = "fly_account_service_mismatch";
pub(super) const ADMIN_UNSUPPORTED_CODE: &str = "fly_admin_unsupported";

/// 账户 service 的管理面，方法与 `AccountAdmin` 一一对应，命令与 handler 里直接 `?`：
/// 目标账户不存在是 404，不是租户成员是带 code `fly_member_not_found` 的 404，`Denied` 与 `CsrfRejected` 是 403，用户名占用与删除时仍被外键引用是 409，
/// 密码与名字不合规以及 `InvalidCredentials` 是 422，限流是 429，存储不可用是 503（命令以 69 退出）；全表见 docs/FLY.md 的「AccountError 的出口」。
#[derive(Clone, Copy)]
pub struct FlyAdmin<'a>(AccountAdminRef<'a>);

impl<'a> From<AccountAdminRef<'a>> for FlyAdmin<'a> {
    fn from(admin: AccountAdminRef<'a>) -> Self {
        Self(admin)
    }
}

impl FlyAdmin<'_> {
    /// 密码被拒时写出最短长度，运维不必去查所用 service 的规则。
    fn failure(&self, error: AccountError) -> AppErr {
        match error {
            AccountError::PasswordRejected => AppErr::unprocessable(format!(
                "the password must have at least {} characters",
                self.min_password_chars()
            ))
            .with_code(PASSWORD_TOO_SHORT_CODE),
            other => account_error_of(other),
        }
    }

    pub fn min_password_chars(&self) -> usize {
        self.0.min_password_chars()
    }

    /// 租户已存在时保留原名；要知道生效的名字用 [`Self::require_tenant`] 回读。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<(), AppErr> {
        let created = self.0.create_tenant(id, name).await;
        created.map_err(|error| self.failure(error))
    }

    pub async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AppErr> {
        let found = self.0.find_tenant(id).await;
        found.map_err(|error| self.failure(error))
    }

    /// 租户不存在是 404：成员表不校验租户，写错的 id 会留下一条日后生效的成员关系。
    pub async fn require_tenant(&self, id: &str) -> Result<AccountTenant, AppErr> {
        self.find_tenant(id).await?.ok_or_else(|| {
            AppErr::new(StatusCode::NOT_FOUND, format!("tenant {id} does not exist"))
        })
    }

    /// 返回新账户的 id，它就是认证记录的 subject。
    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AppErr> {
        let created = self.0.create_user(account).await;
        created.map_err(|error| self.failure(error))
    }

    /// 用户名对应的账户 id，账户不存在时为 `None`。
    pub async fn user_id(&self, username: &str) -> Result<Option<i64>, AppErr> {
        let found = self.0.user_id(username).await;
        found.map_err(|error| self.failure(error))
    }

    /// 用户名对应的账户 id，账户不存在是 404。
    pub async fn require_user_id(&self, username: &str) -> Result<i64, AppErr> {
        self.user_id(username)
            .await?
            .ok_or_else(|| unknown_user(username))
    }

    pub async fn find_by_username(&self, username: &str) -> Result<Option<AccountRecord>, AppErr> {
        let found = self.0.find_by_username(username).await;
        found.map_err(|error| self.failure(error))
    }

    /// 按账户 id 读，不经用户名规整，见 `AccountAdmin::find_by_id`。
    pub async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AppErr> {
        let found = self.0.find_by_id(user).await;
        found.map_err(|error| self.failure(error))
    }

    /// 按 id 升序列出 id 大于 `after` 的账户，至多 `limit` 个。
    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AppErr> {
        let listed = self.0.list_users(after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AppErr> {
        let updated = self.0.set_disabled(user, disabled).await;
        updated.map_err(|error| self.failure(error))
    }

    pub async fn set_password(&self, user: i64, password: SecretString) -> Result<(), AppErr> {
        let updated = self.0.set_password(user, password.expose_secret()).await;
        updated.map_err(|error| self.failure(error))
    }

    /// 删除账户连同成员关系与两步验证，见 `AccountAdmin::delete_user`；账户不存在是 404，业务表经外键引用它时是 409 `account_referenced`。
    pub async fn delete_user(&self, user: i64) -> Result<(), AppErr> {
        let deleted = self.0.delete_user(user).await;
        deleted.map_err(|error| self.failure(error))
    }

    /// 在应用自己的事务里删账户，与业务行的删除一起提交或回滚，见 `SeaOrmAccountService::delete_user_within`：
    /// 事务开在账户表以外的库上是 500 `account_transaction_database_mismatch`，其余错误同 [`Self::delete_user`]；不撤销认证记录。
    /// 账户 service 不是 `SeaOrmAccountService` 是应用接线错误，500 `fly_account_service_mismatch`。
    #[cfg(feature = "fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-seaorm")))]
    pub async fn delete_user_within(
        &self,
        txn: &kxed_plugin_seaorm::sea_orm::DatabaseTransaction,
        user: i64,
    ) -> Result<(), AppErr> {
        use kxed_livecell_fly::seaorm::SeaOrmAccountService;
        let Some(service) = self.0.downcast_ref::<SeaOrmAccountService>() else {
            return Err(AppErr::internal(
                "delete_user_within needs SeaOrmAccountService; the AccountService in use keeps its accounts elsewhere",
            )
            .with_code(SERVICE_MISMATCH_CODE));
        };
        let deleted = service.delete_user_within(txn, user).await;
        deleted.map_err(|error| self.failure(error))
    }

    /// 成员关系已存在时保留原角色；用 [`Self::role`] 回读生效的角色，改角色用 [`Self::set_role`]。
    pub async fn add_member(&self, user: i64, tenant: &str, role: &str) -> Result<(), AppErr> {
        let added = self.0.add_member(user, tenant, role).await;
        added.map_err(|error| self.failure(error))
    }

    pub async fn set_role(&self, user: i64, tenant: &str, role: &str) -> Result<(), AppErr> {
        let updated = self.0.set_role(user, tenant, role).await;
        updated.map_err(|error| self.failure(error))
    }

    /// 返回是否删掉了成员关系：本来不是成员（含写错的租户 id）时为 `false`，什么都不改。
    pub async fn remove_member(&self, user: i64, tenant: &str) -> Result<bool, AppErr> {
        let removed = self.0.remove_member(user, tenant).await;
        removed.map_err(|error| self.failure(error))
    }

    pub async fn role(&self, user: i64, tenant: &str) -> Result<Option<String>, AppErr> {
        let found = self.0.role(user, tenant).await;
        found.map_err(|error| self.failure(error))
    }

    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AppErr> {
        let imported = self.0.import_totp(user, secret).await;
        imported.map_err(|error| self.failure(error))
    }

    pub async fn reset_totp(&self, user: i64) -> Result<(), AppErr> {
        let reset = self.0.reset_totp(user).await;
        reset.map_err(|error| self.failure(error))
    }

    /// 轮换 TOTP 加密密钥后把旧密文按当前密钥重新加密，见 `AccountAdmin::rekey_totp`。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AppErr> {
        let rekeyed = self.0.rekey_totp().await;
        rekeyed.map_err(|error| self.failure(error))
    }
}

pub(super) fn unknown_user(username: &str) -> AppErr {
    AppErr::new(
        StatusCode::NOT_FOUND,
        format!("user {username} does not exist"),
    )
}

/// 命令在读写账户库之前校验写进库的名字：租户 id、租户名与成员角色和账户名同一口径，不合规是 422。
pub(super) fn check_names(names: &[&str]) -> Result<(), AppErr> {
    if names.iter().all(|name| is_valid_account_name(name)) {
        return Ok(());
    }
    Err(account_error_of(AccountError::InvalidName))
}

/// 租户 id 另要能作一个路径段，见 [`is_valid_tenant_id`]。
pub(super) fn check_tenant_id(id: &str) -> Result<(), AppErr> {
    if is_valid_tenant_id(id) {
        return Ok(());
    }
    Err(account_error_of(AccountError::InvalidName))
}

/// [`FlyAdmin`] 与 `fly` 命令共用的 `AccountError` 到 `AppErr` 的表；`AccountError` 自己的文案面向登录页，
/// 这里换成管理面的说法。密码被拒的最短长度只有 `FlyAdmin` 知道，所以它不对外公开。
pub(crate) fn account_error_of(error: AccountError) -> AppErr {
    match error {
        AccountError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "the account does not exist"),
        AccountError::NotMember => AppErr::new(
            StatusCode::NOT_FOUND,
            "the account is not a member of the tenant",
        )
        .with_code(MEMBER_NOT_FOUND_CODE),
        AccountError::Denied | AccountError::CsrfRejected => {
            AppErr::new(StatusCode::FORBIDDEN, error.to_string())
        }
        AccountError::Conflict => {
            AppErr::conflict("the account changed while this ran; check it and run again")
        }
        AccountError::UsernameTaken => {
            AppErr::conflict("the username is already taken").with_code(USERNAME_TAKEN_CODE)
        }
        AccountError::PasswordRejected => {
            AppErr::unprocessable("the password does not meet the account service's length rule")
                .with_code(PASSWORD_TOO_SHORT_CODE)
        }
        AccountError::InvalidName => AppErr::unprocessable(format!(
            "the username, display name, tenant id, tenant name or member role is empty, starts or ends with a space, is longer than {MAX_ACCOUNT_NAME_CHARS} characters, or contains control or invisible characters; a tenant id also cannot contain a slash or be . or .."
        ))
        .with_code(INVALID_NAME_CODE),
        AccountError::Referenced => AppErr::conflict(
            "other rows still reference the account through a foreign key; delete them first, nothing was changed",
        )
        .with_code(ACCOUNT_REFERENCED_CODE),
        AccountError::WrongDatabase => AppErr::internal(
            "the transaction is not on the database of the account table; open it with ctx.db()?.begin_write(), nothing was changed",
        )
        .with_code(WRONG_DATABASE_CODE),
        AccountError::Unavailable => AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{error}; the warn log names the cause, and a missing table or column means the migrations have not run (migrate up)"),
        ),
        AccountError::RateLimited => AppErr::new(StatusCode::TOO_MANY_REQUESTS, error.to_string()),
        // 管理面按 id 操作，没有登录表单：自写 service 在这里返回凭据错误，是这次提交的输入不被接受。
        AccountError::InvalidCredentials => AppErr::unprocessable(error.to_string()),
        AccountError::SignedOut => AppErr::new(StatusCode::UNAUTHORIZED, error.to_string()),
        AccountError::ChallengeInvalid => AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
            .with_code("invalid_login_challenge"),
        _ => AppErr::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 退出码由状态码决定：存储不可用是 503（69），其余各自落在 401、403、404、409、422、429 与 500 上。
    #[test]
    fn account_errors_keep_their_status() {
        for (error, status) in [
            (AccountError::Denied, StatusCode::FORBIDDEN),
            (AccountError::CsrfRejected, StatusCode::FORBIDDEN),
            (AccountError::NotFound, StatusCode::NOT_FOUND),
            (AccountError::NotMember, StatusCode::NOT_FOUND),
            (AccountError::Conflict, StatusCode::CONFLICT),
            (AccountError::UsernameTaken, StatusCode::CONFLICT),
            (
                AccountError::PasswordRejected,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (AccountError::InvalidName, StatusCode::UNPROCESSABLE_ENTITY),
            (AccountError::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
            (AccountError::RateLimited, StatusCode::TOO_MANY_REQUESTS),
            (AccountError::Referenced, StatusCode::CONFLICT),
            (
                AccountError::WrongDatabase,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                AccountError::InvalidCredentials,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (AccountError::SignedOut, StatusCode::UNAUTHORIZED),
            (AccountError::ChallengeInvalid, StatusCode::UNAUTHORIZED),
        ] {
            assert_eq!(account_error_of(error).status(), status, "{error:?}");
        }
        let invalid = account_error_of(AccountError::ChallengeInvalid);
        assert_eq!(invalid.code(), Some("invalid_login_challenge"));
    }

    /// 用户名占用与密码不合规各有自己的文案与 code，运维与脚本不必猜是哪一个。
    #[test]
    fn a_taken_username_and_a_rejected_password_are_told_apart() {
        let taken = account_error_of(AccountError::UsernameTaken);
        let rejected = account_error_of(AccountError::PasswordRejected);
        assert_eq!(taken.code(), Some(USERNAME_TAKEN_CODE));
        assert!(taken.to_string().contains("already taken"), "{taken}");
        assert_ne!(rejected.code(), taken.code());
        assert!(!rejected.to_string().contains("username"), "{rejected}");
        let referenced = account_error_of(AccountError::Referenced);
        assert_eq!(referenced.code(), Some(ACCOUNT_REFERENCED_CODE));
        let elsewhere = account_error_of(AccountError::WrongDatabase);
        assert_eq!(elsewhere.code(), Some(WRONG_DATABASE_CODE));
        let missing = account_error_of(AccountError::NotFound);
        let outsider = account_error_of(AccountError::NotMember);
        assert!(missing.to_string().contains("does not exist"), "{missing}");
        assert_eq!(outsider.code(), Some(MEMBER_NOT_FOUND_CODE));
        assert!(outsider.to_string().contains("not a member"), "{outsider}");
    }

    /// 租户 id、租户名与成员角色和账户名同一口径：空串、超长、控制字符、方向控制符与零宽字符都在写库之前以 422 拒绝。
    #[test]
    fn names_written_by_the_commands_follow_the_account_name_rule() {
        check_names(&["acme", "Acme Inc.", "admin"]).expect("ordinary names pass");
        let too_long = "a".repeat(MAX_ACCOUNT_NAME_CHARS + 1);
        for rejected in [
            "",
            too_long.as_str(),
            "x\n1  root",
            "rtl\u{202E}txt",
            "admin\u{200B}",
            " acme",
        ] {
            let error = check_names(&["acme", rejected]).unwrap_err();
            assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(error.code(), Some(INVALID_NAME_CODE), "{rejected:?}");
            assert!(error.to_string().contains("tenant id"), "{error}");
        }
        check_tenant_id("acme").expect("an ordinary id passes");
        for rejected in ["a/b", ".", "..", ""] {
            let error = check_tenant_id(rejected).unwrap_err();
            assert_eq!(error.code(), Some(INVALID_NAME_CODE), "{rejected:?}");
            assert!(error.to_string().contains("slash"), "{error}");
        }
    }
}
