//! 登录限流的三个维度：（账户, 来源）、来源、账户。单个来源锁不住别人的账户，换用户名也躲不开来源计数。

use super::{block_on, fixture, source, PASSWORD};
use crate::accounts::limits::{MAX_ACCOUNT_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES};
use kxed::plugins::livecell::fly::account::{AccountError, AccountLogin, AccountService};
use std::net::IpAddr;

const WRONG: &str = "not-the-password";

fn authenticated(login: Result<AccountLogin, AccountError>) -> bool {
    matches!(login, Ok(AccountLogin::Authenticated(_)))
}

#[test]
fn one_source_guessing_an_account_is_stopped_without_locking_the_owner_out() {
    block_on(async {
        let (accounts, _) = fixture().await;
        for _ in 0..MAX_PAIR_FAILURES {
            assert_eq!(
                accounts.login("bob", WRONG, source(1)).await.unwrap_err(),
                AccountError::InvalidCredentials
            );
        }
        assert_eq!(
            accounts
                .login("bob", PASSWORD, source(1))
                .await
                .unwrap_err(),
            AccountError::RateLimited
        );
        assert!(authenticated(
            accounts.login("bob", PASSWORD, source(2)).await
        ));
    });
}

#[test]
fn a_source_spraying_many_usernames_is_limited_for_every_account() {
    block_on(async {
        let (accounts, _) = fixture().await;
        for attempt in 0..MAX_SOURCE_FAILURES {
            let username = format!("nobody-{attempt}");
            assert_eq!(
                accounts
                    .login(&username, WRONG, source(1))
                    .await
                    .unwrap_err(),
                AccountError::InvalidCredentials
            );
        }
        assert_eq!(
            accounts
                .login("alice", PASSWORD, source(1))
                .await
                .unwrap_err(),
            AccountError::RateLimited
        );
        assert!(authenticated(
            accounts.login("alice", PASSWORD, source(2)).await
        ));
    });
}

#[test]
fn failures_from_many_sources_limit_the_account_everywhere() {
    block_on(async {
        let (accounts, _) = fixture().await;
        for index in 0..MAX_ACCOUNT_FAILURES {
            let spread = Some(IpAddr::from([
                198,
                51,
                (index / 250) as u8,
                (index % 250) as u8,
            ]));
            assert_eq!(
                accounts.login("bob", WRONG, spread).await.unwrap_err(),
                AccountError::InvalidCredentials
            );
        }
        assert_eq!(
            accounts
                .login("bob", PASSWORD, source(9))
                .await
                .unwrap_err(),
            AccountError::RateLimited
        );
    });
}

/// 攻击者用自己的账户登录成功只退回自己这一次，之前的失败仍然算数。
#[test]
fn a_successful_login_does_not_clear_the_source_count() {
    block_on(async {
        let (accounts, _) = fixture().await;
        for attempt in 0..MAX_SOURCE_FAILURES - 1 {
            let username = format!("nobody-{attempt}");
            let _ = accounts.login(&username, WRONG, source(1)).await;
        }
        assert!(authenticated(
            accounts.login("alice", PASSWORD, source(1)).await
        ));
        assert_eq!(
            accounts
                .login("nobody", WRONG, source(1))
                .await
                .unwrap_err(),
            AccountError::InvalidCredentials
        );
        assert_eq!(
            accounts
                .login("alice", PASSWORD, source(1))
                .await
                .unwrap_err(),
            AccountError::RateLimited
        );
    });
}

#[test]
fn logins_without_a_known_source_share_one_bucket() {
    block_on(async {
        let (accounts, _) = fixture().await;
        for _ in 0..MAX_PAIR_FAILURES {
            let _ = accounts.login("bob", WRONG, None).await;
        }
        assert_eq!(
            accounts.login("bob", PASSWORD, None).await.unwrap_err(),
            AccountError::RateLimited
        );
    });
}
