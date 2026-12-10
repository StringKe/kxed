//! 登录限流的三个维度：（用户名, 来源）、来源、账户。硬锁只落在出过错的来源上，换用户名也躲不开来源计数。

use super::{fixture, source, Fixture, PASSWORD};
use crate::fly::account::{AccountError, AccountLogin, AccountService, NewAccount};
use crate::fly::seaorm::account::{
    SeaOrmAccountService, MAX_ACCOUNT_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES,
};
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

/// 12 个来源各错满（用户名, 来源）额度，失败总数越过账户额度：攻击来源被锁，每个新来源只剩一次尝试，真实用户在新来源输入正确密码照常登录，已登录会话的密码复核不受影响。
pub(super) async fn many_sources(db: &DatabaseConnection) {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let exported = recorder.handle();
    let _recorder = metrics::set_default_local_recorder(&recorder);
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
    let saturated = "kxed_fly_login_limit_saturation_total{limit=\"account\"} ";
    let rendered = exported.render();
    let count = rendered
        .lines()
        .find_map(|line| line.strip_prefix(saturated)?.trim().parse::<f64>().ok());
    assert!(count.is_some_and(|count| count >= 1.0), "{rendered}");
}

/// 一个用户名从各自的来源段先错满（用户名, 来源）额度，再撞满账户额度后各试一次，记下全部响应。
async fn probe(
    accounts: &SeaOrmAccountService,
    username: &str,
    base: i64,
) -> Vec<Result<(), AccountError>> {
    let attempt = |source| async move { accounts.login(username, WRONG, source).await.map(drop) };
    let mut outcomes = Vec::new();
    for _ in 0..=MAX_PAIR_FAILURES {
        outcomes.push(attempt(spread(base)).await);
    }
    let attackers = MAX_ACCOUNT_FAILURES / MAX_PAIR_FAILURES + 2;
    for index in 1..=attackers {
        for _ in 0..MAX_PAIR_FAILURES {
            outcomes.push(attempt(spread(base + index)).await);
        }
    }
    let fresh = spread(base + attackers + 1);
    for _ in 0..2 {
        outcomes.push(attempt(fresh).await);
    }
    outcomes
}

/// 存在与不存在的用户名得到同一串响应：第 6 次同样限流，账户额度满后同样只放行新来源的第一次。
pub(super) async fn unknown_username_is_indistinguishable(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    let known = probe(&accounts, "bob", 0).await;
    let unknown = probe(&accounts, "nobody-at-all", 100).await;
    assert_eq!(known, unknown);
    assert_eq!(
        known[MAX_PAIR_FAILURES as usize],
        Err(AccountError::RateLimited)
    );
    assert_eq!(
        known[known.len() - 2..],
        [
            Err(AccountError::InvalidCredentials),
            Err(AccountError::RateLimited)
        ]
    );
    assert_eq!(
        accounts.login("BOB", WRONG, spread(0)).await.unwrap_err(),
        AccountError::RateLimited
    );
}

/// 大小写、全角与首尾空白变体命中同一账户，共用一份（用户名, 来源）额度；带重音的写法是另一个用户名，正确密码也登录不了 bob。
/// MySQL 轮次上它同时证明 `fly_users` 按 `utf8mb4_bin` 比较：缺省排序规则 `utf8mb4_0900_ai_ci` 下 `böb` 会命中 bob。
pub(super) async fn username_variants_share_one_quota(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    let variants = ["bob", "BOB", "\u{ff42}\u{ff4f}\u{ff42}", " Bob\u{3000}"];
    for variant in variants.iter().cycle().take(MAX_PAIR_FAILURES as usize) {
        assert_eq!(
            accounts.login(variant, WRONG, source(1)).await.unwrap_err(),
            AccountError::InvalidCredentials
        );
    }
    assert_eq!(
        accounts
            .login("\u{ff22}ob", PASSWORD, source(1))
            .await
            .unwrap_err(),
        AccountError::RateLimited
    );
    for accented in ["b\u{f6}b", "b\u{f3}b"] {
        assert_eq!(
            accounts
                .login(accented, PASSWORD, source(2))
                .await
                .unwrap_err(),
            AccountError::InvalidCredentials
        );
    }
    assert!(authenticated(
        accounts.login("BOB", PASSWORD, source(3)).await
    ));

    let account = |username| NewAccount {
        username,
        display_name: "Bob",
        password: PASSWORD,
    };
    assert_eq!(
        accounts
            .create_user(account("\u{ff22}\u{ff2f}\u{ff22}"))
            .await
            .unwrap_err(),
        AccountError::UsernameTaken
    );
    let accented = accounts.create_user(account("b\u{f6}b")).await.unwrap();
    let shown = accounts
        .find_by_username("B\u{d6}B")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (shown.id, shown.identifier.as_str()),
        (accented, "b\u{f6}b")
    );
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

/// 同一 /64 换后缀仍是同一来源：单个 /64 只能用掉账户额度里（用户名, 来源）那 5 次，锁不住账户。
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

/// 并发猜同一账户：放行的次数恰好是上限，其余全部限流；放行后撞上哈希并发名额已满的返回 `Unavailable`，额度照样已占。
pub(super) async fn concurrent_guesses(db: &DatabaseConnection) {
    let accounts = fixture(db).await.accounts;
    let attempts = (0..MAX_PAIR_FAILURES * 3).map(|_| accounts.login("bob", WRONG, source(7)));
    let outcomes = join_all(attempts).await;
    let count = |expected: AccountError| {
        let matching = outcomes
            .iter()
            .filter(|outcome| outcome.as_ref().err() == Some(&expected));
        matching.count()
    };
    let admitted = count(AccountError::InvalidCredentials) + count(AccountError::Unavailable);
    assert_eq!(
        (admitted, count(AccountError::RateLimited)),
        (MAX_PAIR_FAILURES as usize, MAX_PAIR_FAILURES as usize * 2)
    );
}
