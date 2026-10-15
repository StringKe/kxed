//! 登录的附加合同：用户名按 NFKC 加小写规整、按（用户名, 来源）与账户两个维度计数、过时参数的哈希写回且不覆盖并发改密。

use super::{accounts, password, refused, unique};
use crate::{users, AccountLogin, AuthMetrics, SeaOrmAccounts, ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA};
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
    let stored = accounts.find(&created.subject).await.unwrap().unwrap();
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
        let AccountLogin::Authenticated(signed) =
            accounts.login(&variant, password()).await.unwrap()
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
            (422, "username_invalid".to_owned()),
            "bidi controls and zero-width characters are refused like Fly's account names"
        );
    }

    let plain = unique("jose");
    let accented = plain.replacen("jose", "jos\u{e9}", 1);
    let first = accounts.register(&plain, password()).await.unwrap();
    let second = accounts.register(&accented, password()).await.unwrap();
    assert_ne!(first.subject, second.subject);
    let AccountLogin::Authenticated(signed) = accounts.login(&accented, password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    assert_eq!(signed.subject, second.subject);
}

/// 来源 A 打满（用户名, 来源）额度后正确密码也 429，来源 B 照常登录；IPv6 同一个 /64 是同一个来源。
/// 不存在的用户名只计入这个来源共用的额度，已存在的用户名不受它影响。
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
    assert!(from(running, "192.0.2.2")
        .login(&dave, password())
        .await
        .is_ok());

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
    assert!(c.login(&erin, password()).await.is_ok());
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
    let before = AuthMetrics::login_limit_saturated();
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
    assert!(AuthMetrics::login_limit_saturated() > before);
    assert!(from(running, "198.51.100.201")
        .login(&frank, password())
        .await
        .is_ok());
}

/// 每次尝试先占来源的跨用户名额度；用满后查库之前就 429：账户表删掉后这个来源仍得到 429，另一个来源才看到存储不可用。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_a_refused_source_is_turned_away_before_the_lookup() {
    use crate::accounts::{drop_tables, SOURCE_QUOTA};
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("source")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = super::harness(&url).boot().await.unwrap();
    let hank = unique("hank");
    from(&running, "192.0.2.20")
        .register(&hank, password())
        .await
        .unwrap();
    let source = from(&running, "192.0.2.21");
    for index in 0..LOGIN_QUOTA.burst() + 1 {
        let ghost = unique(&format!("ghost{index}"));
        let status = refused(source.login(&ghost, wrong()).await).0;
        assert!(status == 401 || status == 429, "{status}");
    }
    let guard = running.require_state::<crate::AuthSessions>().unwrap();
    let key = format!("{}|192.0.2.21", guard.guard().as_str());
    let limiter = running
        .require_state::<crate::ctx::ProcessSecondFactors>()
        .unwrap()
        .0
        .clone();
    let left = limiter.peek(&SOURCE_QUOTA, &key).await.unwrap().remaining();
    assert!(
        left < SOURCE_QUOTA.burst(),
        "refused attempts are counted per source"
    );
    limiter.hit(&SOURCE_QUOTA, &key, left).await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    drop_tables(&database).await.unwrap();
    assert_eq!(
        refused(source.login(&hank, password()).await),
        (429, "rate_limited".to_owned())
    );
    let other = from(&running, "192.0.2.22").login(&hank, password()).await;
    assert_eq!(
        refused(other).0,
        503,
        "the table is gone, so the 429 came before the lookup"
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// 同一来源的一批并发登录在查库之前原子地占来源额度：走到查库（401）的不超过 `SOURCE_QUOTA`，其余查库之前就 429。
/// 用户名各不相同且都存在，按用户名与账户的额度都只用一次；401 与哈希并发满额的 503 `password_busy` 都来自查过账户表的请求。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_concurrent_attempts_from_one_source_stay_within_its_quota() {
    use crate::SOURCE_QUOTA;
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("concurrent")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = super::harness(&url).boot().await.unwrap();
    let source = from(&running, "192.0.2.30");
    let mut names = Vec::new();
    for index in 0..SOURCE_QUOTA.burst() * 2 {
        let name = unique(&format!("ivy{index}"));
        source.register(&name, password()).await.unwrap();
        names.push(name);
    }
    let mut attempts = tokio::task::JoinSet::new();
    for name in names {
        let source = source.clone();
        attempts.spawn(async move { refused(source.login(&name, wrong()).await) });
    }
    let refusals = attempts.join_all().await;
    let count = |code: &str| refusals.iter().filter(|(_, got)| got == code).count();
    let looked_up = count("invalid_credentials") + count("password_busy");
    let turned_away = count("rate_limited");
    assert_eq!(looked_up + turned_away, refusals.len(), "{refusals:?}");
    assert!(
        looked_up <= SOURCE_QUOTA.burst() as usize,
        "{looked_up} concurrent attempts reached the account table"
    );
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

/// harness 的参数是 m=8；m=16 的哈希算过时，登录成功后以旧哈希为条件写回当前参数的哈希。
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
    assert!(accounts.login(&erin, password()).await.is_ok());
    let upgraded = accounts.find(&created.subject).await.unwrap().unwrap();
    assert!(
        upgraded.password_hash.contains("$m=8,t=1,p=1$"),
        "{}",
        upgraded.password_hash
    );

    // 写回以旧哈希为条件：无论与改密怎样交错，改过的密码都不会被升级写回覆盖。
    set_hash(database, id, stale).await;
    let changed = SecretString::from("battery staple horse");
    let (signed_in, renewed) = tokio::join!(
        accounts.login(&erin, password()),
        accounts.change_password(&created.subject, changed.clone()),
    );
    renewed.unwrap();
    let _ = signed_in;
    assert!(accounts.login(&erin, changed).await.is_ok());
    assert_eq!(
        refused(accounts.login(&erin, password()).await),
        (401, "invalid_credentials".to_owned())
    );
}
