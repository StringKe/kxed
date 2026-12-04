use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, SecretString};
use kxed_livecell::fly::account::{
    AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountService, AccountTenant,
    PendingTotp,
};
use kxed_livecell::Viewer;
use kxed_plugins::auth::{LoginOptions, LoginStep};
use kxed_plugins::livecell::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts};
use kxed_plugins::seaorm::SeaOrmPlugin;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

struct Directory {
    totp: Mutex<bool>,
}

impl Default for Directory {
    fn default() -> Self {
        Self {
            totp: Mutex::new(false),
        }
    }
}

impl Directory {
    fn require_totp(&self) {
        *self.totp.lock().unwrap() = true;
    }

    fn principal() -> AccountPrincipal {
        AccountPrincipal {
            subject: "alice".to_string(),
            security_stamp: "1".to_string(),
        }
    }
}

impl AccountService for Directory {
    async fn login(
        &self,
        username: &str,
        password: &str,
        _: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        if username != "alice" || password != "correct-password" {
            return Err(AccountError::InvalidCredentials);
        }
        let principal = Self::principal();
        Ok(if *self.totp.lock().unwrap() {
            AccountLogin::Challenge(principal)
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        if *principal != Self::principal() || code != "recovery-code" {
            return Err(AccountError::InvalidCredentials);
        }
        Ok(Self::principal())
    }

    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("alice") && stamp == "1")
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("alice"))
    }

    async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
        Ok(AccountProfile {
            username: "alice".to_string(),
            display_name: "Alice".to_string(),
            totp_enabled: *self.totp.lock().unwrap(),
        })
    }

    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }

    async fn change_password(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Ok(())
    }

    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(Vec::new())
    }

    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }

    async fn begin_totp(&self, _: &Viewer, _: &str) -> Result<PendingTotp, AccountError> {
        Err(AccountError::Denied)
    }

    async fn confirm_totp(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }

    async fn disable_totp(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
}

/// 应用自己实现的 `AccountService` 同样走 JSON 两步登录：密码一步与第二步都经它的 `login` 与 `challenge`，签发时按它核对安全戳。
#[tokio::test]
async fn json_login_runs_on_an_application_account_service() {
    let directory = Arc::new(Directory::default());
    let accounts = FlyAccounts::new("/account", "/admin", directory.clone()).unwrap();
    let app_key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    let mut running = PluginHarness::new()
        .config_override("app.key", app_key.as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(Arc::new(accounts)))
        .boot()
        .await
        .unwrap();
    let factors = running.app().fly_two_factor().unwrap();
    let refused = factors
        .login("alice", SecretString::from("not-the-password"), None)
        .await
        .expect_err("a wrong password is refused");
    assert_eq!(refused.code(), Some("invalid_credentials"));

    directory.require_totp();
    let step = factors
        .login("alice", SecretString::from("correct-password"), None)
        .await;
    let Ok(LoginStep::Challenge(challenge)) = step else {
        panic!("an account with TOTP gets a challenge");
    };
    let wrong = factors.verify(&challenge, "000000").await.unwrap_err();
    assert_eq!(wrong.code(), Some("invalid_two_factor"));
    let verified = factors.verify(&challenge, "recovery-code").await.unwrap();
    assert_eq!(verified.subject, "alice");
    let issued = factors
        .auth_sessions()
        .issue_token(verified, LoginOptions::default())
        .await
        .unwrap();
    let identity = factors
        .auth_sessions()
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "alice");
    running.shutdown().await.unwrap();
}
