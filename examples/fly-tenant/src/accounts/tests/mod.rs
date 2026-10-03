mod enrollment;
mod limits;

use super::TenantAccounts;
use crate::db::{self, Db};
use crate::secrets::SecretBox;
use crate::seed::{seed, DAVE_TOTP_SECRET};
use crate::totp::{code_at, STEP_SECONDS};
use kxed::plugins::livecell::fly::account::{
    AccountChallenge, AccountError, AccountLogin, AccountService,
};
use kxed::plugins::livecell::Viewer;
use std::future::Future;
use std::net::IpAddr;

const PASSWORD: &str = "seed-password-for-unit-tests";
const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn block_on<F: Future>(future: F) -> F::Output {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

fn source(last: u8) -> Option<IpAddr> {
    Some(IpAddr::from([192, 0, 2, last]))
}

async fn fixture() -> (TenantAccounts, Db) {
    let database = db::connect("sqlite::memory:", 1)
        .await
        .expect("in-memory database");
    let secrets = || SecretBox::from_hex(TOTP_KEY).expect("test key");
    seed(&database, PASSWORD, &secrets()).await.expect("seed");
    let accounts = TenantAccounts::new(database.clone(), secrets()).expect("accounts");
    (accounts, database)
}

async fn challenge(accounts: &TenantAccounts, username: &str) -> AccountChallenge {
    match accounts
        .login(username, PASSWORD, source(1))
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
        let (accounts, database) = fixture().await;
        let stored: String = db::one(
            &database,
            "SELECT totp_secret FROM fly_users WHERE id = 1004",
            vec![],
        )
        .await
        .unwrap()
        .unwrap()
        .try_get("", "totp_secret")
        .unwrap();
        assert_ne!(stored, const_hex::encode(DAVE_TOTP_SECRET));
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
        let (accounts, _) = fixture().await;
        let AccountLogin::Authenticated(before) =
            accounts.login("alice", PASSWORD, source(1)).await.unwrap()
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
fn tenant_selection_and_panel_access_follow_memberships() {
    block_on(async {
        let (accounts, _) = fixture().await;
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
