//! 登录的附加合同：用户名按 NFKC 加小写规整、按（用户名, 来源）与账户两个维度计数、过时参数的哈希写回且不覆盖并发改密。

use super::{account_id, accounts, password, refused, unique};
use crate::auth::{
    users, AuthMetrics, LoginStep, SeaOrmAccounts, ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA,
};
use argon2::{Algorithm, Argon2, Params, PasswordHasher as _, Version};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::SecretString;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

pub(super) async fn contract(running: &RunningPluginHarness, database: &DatabaseConnection) {
    let accounts = accounts(running);
    normalized_names(&accounts).await;
    quota(running).await;
    account_saturation(running).await;
    rehash(&accounts, database).await;
}

pub(super) fn from(running: &RunningPluginHarness, source: &str) -> SeaOrmAccounts {
    accounts(running).with_source(Some(source.parse().unwrap()))
}

pub(super) fn wrong() -> SecretString {
    SecretString::from("wrong horse")
}

/// 只差大小写或全角半角的用户名是同一个账户，只差重音的是两个账户；结论不随 PostgreSQL、MySQL、TiDB 或 SQLite 变化。
async fn normalized_names(accounts: &SeaOrmAccounts) {
    let name = unique("carol");
    let mixed = name.replacen('c', "C", 1);
    let created = accounts.register(&mixed, password()).await.unwrap();
    let id = account_id(&created.subject);
    let stored = accounts.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(stored.username, name, "usernames are stored lowercase");
    for variant in [name.clone(), name.replacen('c', "\u{ff23}", 1)] {
        assert_eq!(
            refused(accounts.register(&variant, password()).await),
            (409, "username_taken".to_owned())
        );
    }
    for variant in [
        name.to_uppercase(),
        name.replacen("carol", "\u{ff43}arol", 1),
    ] {
        let LoginStep::Authenticated(signed) = accounts.login(&variant, password()).await.unwrap()
        else {
            panic!("an account without TOTP signs in with the password alone");
        };
        assert_eq!(signed.subject, created.subject);
        let found = accounts.find_by_username(&variant).await.unwrap().unwrap();
        assert_eq!(found.id.to_string(), created.subject);
    }

    for spoof in [
        format!("{name}\u{200B}"),
        format!("\u{202E}{name}"),
        format!("{name}\u{FEFF}x"),
    ] {
        assert_eq!(
            refused(accounts.register(&spoof, password()).await),
            (422, "invalid_username".to_owned()),
            "bidi controls and zero-width characters are refused like Fly's account names"
        );
    }

    let plain = unique("jose");
    let accented = plain.replacen("jose", "jos\u{e9}", 1);
    let first = accounts.register(&plain, password()).await.unwrap();
    let second = accounts.register(&accented, password()).await.unwrap();
    assert_ne!(first.subject, second.subject);
    let LoginStep::Authenticated(signed) = accounts.login(&accented, password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    assert_eq!(signed.subject, second.subject);
}

/// 来源 A 耗尽 `(用户名, 来源)` 配额后正确密码同样返回 429，来源 B 正常登录（同一 IPv6 /64 视为同一来源）；未知用户名仅计入来源共用配额，不影响已知用户名。
async fn quota(running: &RunningPluginHarness) {
    let dave = unique("dave");
    let a = from(running, "192.0.2.1");
    a.register(&dave, password()).await.unwrap();
    for _ in 0..LOGIN_QUOTA.burst() {
        assert_eq!(
            refused(a.login(&dave, wrong()).await),
            (401, "invalid_credentials".to_owned())
        );
    }
    assert_eq!(
        refused(a.login(&dave, password()).await),
        (429, "rate_limited".to_owned())
    );
    if let Err(error) = from(running, "192.0.2.2").login(&dave, password()).await {
        panic!("another source still logs in: {error:?}");
    }

    let erin = unique("erin");
    a.register(&erin, password()).await.unwrap();
    for _ in 0..LOGIN_QUOTA.burst() {
        let attempt = from(running, "2001:db8::1").login(&erin, wrong()).await;
        assert_eq!(refused(attempt), (401, "invalid_credentials".to_owned()));
    }
    assert_eq!(
        refused(
            from(running, "2001:db8::ffff")
                .login(&erin, password())
                .await
        ),
        (429, "rate_limited".to_owned()),
        "addresses in one IPv6 /64 share a source"
    );

    let c = from(running, "192.0.2.3");
    for index in 0..LOGIN_QUOTA.burst() {
        let ghost = unique(&format!("ghost{index}"));
        assert_eq!(
            refused(c.login(&ghost, wrong()).await),
            (401, "invalid_credentials".to_owned())
        );
    }
    assert_eq!(
        refused(c.login(&unique("ghost"), wrong()).await),
        (429, "rate_limited".to_owned()),
        "unknown usernames share the source's quota"
    );
    if let Err(error) = c.login(&erin, password()).await {
        panic!("a known account logs in with the correct password: {error:?}");
    }
}

/// 分散来源撞满账户维度额度后，不整体锁账户：用过放行机会的来源 429，新来源的正确密码照常登录，并计入满额指标。
async fn account_saturation(running: &RunningPluginHarness) {
    let frank = unique("frank");
    from(running, "198.51.100.1")
        .register(&frank, password())
        .await
        .unwrap();
    let sources = ACCOUNT_LOGIN_QUOTA.burst().div_ceil(LOGIN_QUOTA.burst());
    for source in 0..sources {
        let attacker = from(running, &format!("198.51.100.{}", source + 10));
        for _ in 0..LOGIN_QUOTA.burst() {
            assert_eq!(
                refused(attacker.login(&frank, wrong()).await),
                (401, "invalid_credentials".to_owned())
            );
        }
    }
    let before = AuthMetrics::login_limit_saturation_total();
    let late = from(running, "198.51.100.200");
    let mut admitted = 0;
    let refusal = loop {
        let refusal = refused(late.login(&frank, wrong()).await);
        if refusal.0 != 401 {
            break refusal;
        }
        admitted += 1;
        assert!(
            admitted < LOGIN_QUOTA.burst(),
            "the saturated account stops this source before its own quota"
        );
    };
    assert_eq!(refusal, (429, "rate_limited".to_owned()));
    assert!(AuthMetrics::login_limit_saturation_total() > before);
    if let Err(error) = from(running, "198.51.100.201")
        .login(&frank, password())
        .await
    {
        panic!("the login after saturation succeeds: {error:?}");
    }
}

/// 测试基座哈希参数为 `m=8`；`m=16` 与当前参数不符，登录成功后以原存储哈希为条件写回当前参数哈希。
fn stale_hash(password: &str) -> String {
    let params = Params::new(16, 1, 1, Some(Params::DEFAULT_OUTPUT_LEN)).unwrap();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes())
        .unwrap()
        .to_string()
}

async fn set_hash(database: &DatabaseConnection, id: i64, hash: String) {
    users::Entity::update_many()
        .col_expr(users::Column::PasswordHash, Expr::val(hash))
        .filter(users::Column::Id.eq(id))
        .exec(database)
        .await
        .unwrap();
}

async fn rehash(accounts: &SeaOrmAccounts, database: &DatabaseConnection) {
    let erin = unique("erin");
    let created = accounts.register(&erin, password()).await.unwrap();
    let id: i64 = created.subject.parse().unwrap();
    let stale = stale_hash("correct horse battery");
    set_hash(database, id, stale.clone()).await;
    if let Err(error) = accounts.login(&erin, password()).await {
        panic!("a stale hash still verifies: {error:?}");
    }
    let upgraded = accounts.find_by_id(id).await.unwrap().unwrap();
    assert!(
        upgraded.password_hash.contains("$m=8,t=1,p=1$"),
        "{}",
        upgraded.password_hash
    );

    // 条件写回比对读取时的存储哈希：无论与改密如何并发交错，均不会覆盖新密码。
    set_hash(database, id, stale).await;
    let changed = SecretString::from("battery staple horse");
    let (signed_in, renewed) = tokio::join!(
        accounts.login(&erin, password()),
        accounts.set_password(id, changed.clone()),
    );
    renewed.unwrap().expect("the account exists");
    let _ = signed_in;
    if let Err(error) = accounts.login(&erin, changed).await {
        panic!("the changed password logs in: {error:?}");
    }
    assert_eq!(
        refused(accounts.login(&erin, password()).await),
        (401, "invalid_credentials".to_owned())
    );
}
