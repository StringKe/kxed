//! 命令与 handler 用的账户管理面：`FlyAccounts::admin()` 返回 [`FlyAdmin`]，它的失败已经是带状态码的 `AppErr`，
//! 转换表在 `account_error`。

use super::account_error::{account_error_of, PASSWORD_TOO_SHORT_CODE, TENANT_NOT_FOUND_CODE};
use kxed_core::{AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell_fly::account::{
    is_valid_account_name, is_valid_tenant_id, AccountAdminRef, AccountError, AccountRecord,
    AccountTenant, ManagerGuard, MemberRecord, NewAccount, TotpRekey,
};

#[cfg(feature = "fly-seaorm")]
pub(super) const SERVICE_MISMATCH_CODE: &str = "fly_account_service_mismatch";
pub(super) const ADMIN_UNSUPPORTED_CODE: &str = "fly_admin_unsupported";

/// 账户 service 的管理面，方法与 `AccountAdmin` 一一对应，命令与 handler 里直接 `?`：
/// 目标账户不存在是 404，不是租户成员是带 code `fly_member_not_found` 的 404，`Denied` 与 `CsrfRejected` 是 403，用户名占用、删除时仍被外键引用与保不住最后一个管理员是 409，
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

    /// 租户不存在是带 code `fly_tenant_not_found` 的 404：成员表不校验租户，写错的 id 会留下一条日后生效的成员关系。
    pub async fn require_tenant(&self, id: &str) -> Result<AccountTenant, AppErr> {
        self.find_tenant(id).await?.ok_or_else(|| {
            AppErr::new(StatusCode::NOT_FOUND, format!("tenant {id} does not exist"))
                .with_code(TENANT_NOT_FOUND_CODE)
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

    /// 只列规整后的用户名以 `prefix` 开头的账户，按用户名升序，下一页把上一页最后一个用户名传回 `after`。
    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AppErr> {
        let listed = self.0.list_users_by_prefix(prefix, after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    /// 按账户 id 升序列出租户的成员与角色，至多 `limit` 个；租户不存在时是空表，要报 404 先调 [`Self::require_tenant`]。
    pub async fn list_members(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AppErr> {
        let listed = self.0.list_members(tenant, after, limit).await;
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

    /// 返回是否新加了成员关系：已存在时保留原角色并返回 `false`；用 [`Self::role`] 回读生效的角色，改角色用 [`Self::update_member`]。
    pub async fn add_member(&self, user: i64, tenant: &str, role: &str) -> Result<bool, AppErr> {
        let added = self.0.add_member(user, tenant, role).await;
        added.map_err(|error| self.failure(error))
    }

    /// 改成员角色，见 `AccountAdmin::update_member`。`guard` 通常是 `FlyAccounts::manager_guard()` 给出的登记的管理员角色：
    /// 改动会让租户里不再有管理员时什么都不改，返回带 code `fly_last_manager_conflict` 的 409；不是成员是带 code `fly_member_not_found` 的 404。
    pub async fn update_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
        guard: ManagerGuard<'_>,
    ) -> Result<(), AppErr> {
        let updated = self.0.update_member(user, tenant, role, guard).await;
        updated.map_err(|error| self.failure(error))
    }

    /// 移出租户，见 `AccountAdmin::remove_member`；守卫与失败同 [`Self::update_member`]。
    pub async fn remove_member(
        &self,
        user: i64,
        tenant: &str,
        guard: ManagerGuard<'_>,
    ) -> Result<(), AppErr> {
        let removed = self.0.remove_member(user, tenant, guard).await;
        removed.map_err(|error| self.failure(error))
    }

    /// 建租户与它的第一个成员在一个事务里提交，返回是否建成；租户已存在时为 `false`，什么都不改，账户已不存在时是 404。
    pub async fn create_tenant_with_member(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AppErr> {
        let created = self.0.create_tenant_with_member(id, name, user, role).await;
        created.map_err(|error| self.failure(error))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::account_error::INVALID_NAME_CODE;
    use kxed_livecell_fly::account::MAX_ACCOUNT_NAME_CHARS;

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
