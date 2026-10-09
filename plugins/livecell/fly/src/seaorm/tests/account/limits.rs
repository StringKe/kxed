//! 登录限流的三个维度：（账户, 来源）、来源、账户。硬锁只落在出过错的来源上，换用户名也躲不开来源计数。

use super::{fixture, source, Fixture, PASSWORD};
use crate::account::{AccountError, AccountLogin, AccountService};
use crate::seaorm::account::{MAX_ACCOUNT_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES};
use futures_util::future::join_all;
use sea_orm::DatabaseConnection;
use std::net::IpAddr;

const WRONG: &str = "not-the-password";

fn authenticated(login: Result<AccountLogin, AccountError>) -> bool {
    matches!(login, Ok(AccountLogin::Authenticated(_)))
}

pub(super) async fn pair(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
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
}

pub(super) async fn source_spray(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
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
}

fn spread(index: i64) -> Option<IpAddr> {
    Some(IpAddr::from([
        198,
        51,
        (index / 250) as u8,
        (index % 250) as u8,
    ]))
}

/// 12 个来源各错满（账户, 来源）额度，失败总数越过账户额度：攻击来源被锁，
/// 每个新来源只剩一次尝试，真实用户在新来源输入正确密码照常登录，已登录会话的密码复核不受影响。
pub(super) async fn many_sources(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let attackers = MAX_ACCOUNT_FAILURES / MAX_PAIR_FAILURES + 2;
    for index in 0..attackers {
        for _ in 0..MAX_PAIR_FAILURES {
            let _ = accounts.login("bob", WRONG, spread(index)).await;
        }
    }
    for index in [0, attackers - 1] {
        assert_eq!(
            accounts
                .login("bob", PASSWORD, spread(index))
                .await
                .unwrap_err(),
            AccountError::RateLimited
        );
    }
    let guesser = spread(attackers);
    assert_eq!(
        accounts.login("bob", WRONG, guesser).await.unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert_eq!(
        accounts.login("bob", PASSWORD, guesser).await.unwrap_err(),
        AccountError::RateLimited
    );
    assert!(accounts
        .begin_totp(&Fixture::viewer(fixture.bob), PASSWORD)
        .await
        .is_ok());
    assert!(authenticated(
        accounts.login("bob", PASSWORD, source(9)).await
    ));
}

/// 攻击者用自己的账户登录成功只退回自己这一次，之前的失败仍然算数。
pub(super) async fn success_keeps_source_count(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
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
}

fn v6(subnet: u16, host: u16) -> Option<IpAddr> {
    Some(IpAddr::from([
        0x2001_u16, 0xdb8, 0, subnet, host, 0x1234, 0x5678, host,
    ]))
}

/// 同一 /64 换后缀仍是同一来源：单个 /64 只能用掉账户额度里（账户, 来源）那 5 次，锁不住账户。
pub(super) async fn ipv6_prefix(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    for host in 0..MAX_PAIR_FAILURES as u16 {
        assert_eq!(
            accounts.login("bob", WRONG, v6(1, host)).await.unwrap_err(),
            AccountError::InvalidCredentials
        );
    }
    assert_eq!(
        accounts
            .login("bob", PASSWORD, v6(1, 0xfff))
            .await
            .unwrap_err(),
        AccountError::RateLimited
    );
    assert!(authenticated(
        accounts.login("bob", PASSWORD, v6(2, 1)).await
    ));
    let mapped = Some(IpAddr::from([0_u16, 0, 0, 0, 0, 0xffff, 0xc000, 0x0201]));
    for _ in 0..MAX_PAIR_FAILURES {
        let _ = accounts.login("alice", WRONG, source(1)).await;
    }
    assert_eq!(
        accounts.login("alice", PASSWORD, mapped).await.unwrap_err(),
        AccountError::RateLimited
    );
}

pub(super) async fn unknown_source(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    for _ in 0..MAX_PAIR_FAILURES {
        let _ = accounts.login("bob", WRONG, None).await;
    }
    assert_eq!(
        accounts.login("bob", PASSWORD, None).await.unwrap_err(),
        AccountError::RateLimited
    );
}

/// 并发猜同一账户：放行的次数恰好是上限，其余全部限流。
pub(super) async fn concurrent_guesses(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    let attempts = (0..MAX_PAIR_FAILURES * 3).map(|_| accounts.login("bob", WRONG, source(7)));
    let outcomes = join_all(attempts).await;
    let refused = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Err(AccountError::InvalidCredentials)))
        .count();
    let limited = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Err(AccountError::RateLimited)))
        .count();
    assert_eq!(
        (refused, limited),
        (MAX_PAIR_FAILURES as usize, MAX_PAIR_FAILURES as usize * 2)
    );
}
