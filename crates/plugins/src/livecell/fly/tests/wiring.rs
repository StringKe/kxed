//! 应用接线错误在 handler 里与 core 的 `state_not_registered` 同类：`AppErr::wiring` 的 500 带 code，文案只进命令行与日志。
//! 账户 service 没有管理面时 `admin` 报 `fly_admin_unsupported`，管理面不是 `SeaOrmAccountService` 时 `delete_user_within` 报 `fly_account_service_mismatch`。

use super::service::Directory;
use crate::livecell::FlyAccounts;
use kxed_core::StatusCode;

#[test]
fn a_service_without_admin_operations_is_a_wiring_error() {
    let accounts = FlyAccounts::new("/account", "/admin", Directory::default()).unwrap();
    let Err(error) = accounts.admin() else {
        panic!("Directory has no admin operations");
    };
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("fly_admin_unsupported"));
    let cause = error.internal_cause().unwrap_or_default();
    assert!(cause.contains("no admin operations"), "{cause}");
    assert_settled(&error);
    assert!(accounts.admin_if_supported().is_none());
}

/// 接线错误重发得到同样结果、什么都没执行：Task 不按幂等重试到死信，Fly 页面不说「可能已经生效」。
fn assert_settled(error: &kxed_core::AppErr) {
    use kxed_core::{CallFailure, FailureClass};
    assert_eq!(error.class(), FailureClass::Settled, "{error:?}");
    assert!(!error.may_have_executed(), "{error:?}");
}

/// 自助注册不依赖 SeaORM：`FlyAccountPlugin::new` 也能打开注册页，service 没有覆写 `register` 时提交 403、不登录。
#[tokio::test]
async fn registration_opens_on_any_account_service() {
    let mut fixture = super::support::Fixture::registering().await;
    let page = fixture.browser.get("/account/register").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let password = "correct-password";
    let fields = [
        ("username", "erin"),
        ("password", password),
        ("password_confirmation", password),
    ];
    let csrf = page.csrf();
    let refused = fixture
        .browser
        .post("/account/register", &csrf, &fields)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.html);
    let profile = fixture.browser.get("/account/profile").await;
    assert_ne!(profile.status, StatusCode::OK, "{}", profile.html);
    fixture.running.shutdown().await.unwrap();
}

#[cfg(feature = "livecell-fly-seaorm")]
mod elsewhere {
    use crate::livecell::FlyAccounts;
    use crate::seaorm::sea_orm::{Database, TransactionTrait};
    use kxed_core::StatusCode;
    use kxed_livecell::fly::account::*;
    use kxed_livecell::Viewer;
    use std::net::IpAddr;

    /// 有管理面、账户却不在 SeaORM 表里的自定义 service；用例只走到类型判定，其余方法都不该被调用。
    struct Ledger;

    const UNUSED: AccountError = AccountError::Unavailable;

    impl AccountService for Ledger {
        async fn login(
            &self,
            _: &str,
            _: &str,
            _: Option<IpAddr>,
        ) -> Result<AccountLogin, AccountError> {
            Err(UNUSED)
        }
        async fn challenge(
            &self,
            _: &AccountPrincipal,
            _: &str,
        ) -> Result<AccountPrincipal, AccountError> {
            Err(UNUSED)
        }
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Err(UNUSED)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Err(UNUSED)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(UNUSED)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn change_password(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Err(UNUSED)
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn begin_totp(&self, _: &Viewer, _: &str) -> Result<PendingTotp, AccountError> {
            Err(UNUSED)
        }
        async fn confirm_totp(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn disable_totp(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
            Some(AccountAdminRef::new(self))
        }
    }

    impl AccountAdmin for Ledger {
        async fn create_tenant(&self, _: &str, _: &str) -> Result<bool, AccountError> {
            Err(UNUSED)
        }
        async fn provision_tenant(
            &self,
            _: &str,
            _: &str,
            _: i64,
            _: &str,
        ) -> Result<bool, AccountError> {
            Err(UNUSED)
        }
        async fn find_tenant(&self, _: &str) -> Result<Option<AccountTenant>, AccountError> {
            Err(UNUSED)
        }
        async fn list_tenants(
            &self,
            _: Option<&str>,
            _: u64,
        ) -> Result<Vec<AccountTenant>, AccountError> {
            Err(UNUSED)
        }
        async fn list_tenants_page(
            &self,
            _: TenantListSort,
            _: u64,
            _: u64,
        ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
            Err(UNUSED)
        }
        async fn list_users_page(
            &self,
            _: Option<&str>,
            _: UserListSort,
            _: u64,
            _: u64,
        ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
            Err(UNUSED)
        }
        async fn list_members_in_tenant_page(
            &self,
            _: &str,
            _: MemberListSort,
            _: u64,
            _: u64,
        ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
            Err(UNUSED)
        }
        fn min_password_chars(&self) -> usize {
            12
        }
        async fn create_user(&self, _: NewAccount<'_>) -> Result<i64, AccountError> {
            Err(UNUSED)
        }
        async fn find_user_id(&self, _: &str) -> Result<Option<i64>, AccountError> {
            Err(UNUSED)
        }
        async fn find_by_username(&self, _: &str) -> Result<Option<AccountRecord>, AccountError> {
            Err(UNUSED)
        }
        async fn find_by_id(&self, _: i64) -> Result<Option<AccountRecord>, AccountError> {
            Err(UNUSED)
        }
        async fn find_security_stamp(&self, _: i64) -> Result<Option<String>, AccountError> {
            Err(UNUSED)
        }
        async fn list_users(
            &self,
            _: Option<i64>,
            _: u64,
        ) -> Result<Vec<AccountRecord>, AccountError> {
            Err(UNUSED)
        }
        async fn list_users_by_prefix(
            &self,
            _: &str,
            _: Option<&str>,
            _: u64,
        ) -> Result<Vec<AccountRecord>, AccountError> {
            Err(UNUSED)
        }
        async fn list_members_in_tenant(
            &self,
            _: &str,
            _: Option<i64>,
            _: u64,
        ) -> Result<Vec<MemberRecord>, AccountError> {
            Err(UNUSED)
        }
        async fn set_disabled(&self, _: i64, _: bool) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn set_password(&self, _: i64, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn delete_user(&self, _: i64) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn add_member_in_tenant(
            &self,
            _: i64,
            _: &str,
            _: &str,
        ) -> Result<bool, AccountError> {
            Err(UNUSED)
        }
        async fn update_member_in_tenant(
            &self,
            _: i64,
            _: &str,
            _: &str,
        ) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn remove_member_in_tenant(&self, _: i64, _: &str) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn find_role_in_tenant(
            &self,
            _: i64,
            _: &str,
        ) -> Result<Option<String>, AccountError> {
            Err(UNUSED)
        }
        async fn import_totp(&self, _: i64, _: &[u8]) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn reset_totp(&self, _: i64) -> Result<(), AccountError> {
            Err(UNUSED)
        }
        async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
            Err(UNUSED)
        }
    }

    #[tokio::test]
    async fn deleting_within_a_transaction_needs_the_seaorm_service() {
        let accounts = FlyAccounts::new("/account", "/admin", Ledger).unwrap();
        let admin = accounts.admin().unwrap();
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let txn = db.begin().await.unwrap();
        let error = admin.delete_user_within(&txn, 1).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("fly_account_service_mismatch"));
        let cause = error.internal_cause().unwrap_or_default();
        assert!(cause.contains("needs SeaOrmAccountService"), "{cause}");
        super::assert_settled(&error);
        txn.rollback().await.unwrap();
    }
}
