use super::{TenantAccounts, MAX_FAILURES};
use crate::db;
use crate::seed::{seed, DAVE_TOTP_SECRET};
use crate::totp::{code_at, STEP_SECONDS};
use kxed::plugins::livecell::fly::account::{
    AccountChallenge, AccountError, AccountLogin, AccountService,
};
use kxed::plugins::livecell::Viewer;
use std::future::Future;

const PASSWORD: &str = "seed-password-for-unit-tests";

fn block_on<F: Future>(future: F) -> F::Output {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

async fn fixture() -> TenantAccounts {
    let database = db::connect("sqlite::memory:", 1)
        .await
        .expect("in-memory database");
    seed(&database, PASSWORD).await.expect("seed");
    TenantAccounts::new(database).expect("accounts")
}

async fn challenge(accounts: &TenantAccounts, username: &str) -> AccountChallenge {
    match accounts
        .login(username, PASSWORD)
        .await
        .expect("password accepted")
    {
        AccountLogin::Challenge(challenge) => challenge,
        AccountLogin::Authenticated(_) => {
            panic!("{username} must be challenged for a second factor")
        }
    }
}

fn current_code(secret: &[u8]) -> String {
    code_at(secret, db::now().div_euclid(STEP_SECONDS))
}

#[test]
fn a_totp_code_is_accepted_once_even_across_fresh_challenges() {
    block_on(async {
        let accounts = fixture().await;
        let code = current_code(DAVE_TOTP_SECRET);
        let first = challenge(&accounts, "dave").await;
        assert_eq!(
            accounts.challenge(&first, &code).await.unwrap().subject,
            "1004"
        );
        let second = challenge(&accounts, "dave").await;
        assert_eq!(
            accounts.challenge(&second, &code).await.unwrap_err(),
            AccountError::InvalidCredentials
        );
    });
}

#[test]
fn recovery_codes_are_single_use_and_enrollment_rotates_the_security_stamp() {
    block_on(async {
        let accounts = fixture().await;
        let AccountLogin::Authenticated(before) = accounts.login("alice", PASSWORD).await.unwrap()
        else {
            panic!("alice has no second factor yet");
        };
        let alice = Viewer::authenticated("1001");
        let enrollment = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
        let secret = data_encoding::BASE32_NOPAD
            .decode(enrollment.secret.as_bytes())
            .unwrap();
        accounts
            .confirm_totp(&alice, &current_code(&secret))
            .await
            .unwrap();
        assert!(!accounts
            .session_valid(&alice, &before.security_stamp)
            .await
            .unwrap());

        let recovery = &enrollment.recovery_codes[0];
        let first = challenge(&accounts, "alice").await;
        assert_eq!(
            accounts.challenge(&first, recovery).await.unwrap().subject,
            "1001"
        );
        let second = challenge(&accounts, "alice").await;
        assert_eq!(
            accounts.challenge(&second, recovery).await.unwrap_err(),
            AccountError::InvalidCredentials
        );
        assert_eq!(
            accounts
                .challenge(&second, &enrollment.recovery_codes[1])
                .await
                .unwrap()
                .subject,
            "1001"
        );
    });
}

#[test]
fn repeated_wrong_passwords_lock_the_account_including_the_right_password() {
    block_on(async {
        let accounts = fixture().await;
        for _ in 0..MAX_FAILURES {
            assert_eq!(
                accounts.login("bob", "not-the-password").await.unwrap_err(),
                AccountError::InvalidCredentials
            );
        }
        assert_eq!(
            accounts.login("bob", "not-the-password").await.unwrap_err(),
            AccountError::RateLimited
        );
        assert_eq!(
            accounts.login("bob", PASSWORD).await.unwrap_err(),
            AccountError::RateLimited
        );
        assert!(matches!(
            accounts.login("alice", PASSWORD).await.unwrap(),
            AccountLogin::Authenticated(_)
        ));
    });
}

#[test]
fn tenant_selection_and_panel_access_follow_memberships() {
    block_on(async {
        let accounts = fixture().await;
        let carol = Viewer::authenticated("1003");
        assert_eq!(
            accounts.select_tenant(&carol, "acme").await.unwrap_err(),
            AccountError::Denied
        );
        accounts.select_tenant(&carol, "globex").await.unwrap();
        let tenants = accounts.tenants(&carol).await.unwrap();
        assert_eq!(
            tenants
                .iter()
                .map(|tenant| tenant.id.as_str())
                .collect::<Vec<_>>(),
            ["globex"]
        );
        assert!(!accounts
            .allows(
                "admin",
                &carol.clone().with_tenant("acme"),
                "/t/acme/orders"
            )
            .await
            .unwrap());
        assert!(accounts
            .allows("admin", &carol.with_tenant("globex"), "/t/globex/orders")
            .await
            .unwrap());
        assert!(!accounts
            .allows("admin", &Viewer::authenticated("1002"), "/t/acme/orders")
            .await
            .unwrap());
    });
}
