use crate::{
    AuthPrincipal, AuthStore, LoginOptions, RevokeScope, SqlAuthStore, StatefulAuthConfig,
};
use kxed_core::audit::{as_actor, now_expr, Actor, SqlDialect};
use kxed_core::ExposeSecret;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn options(url: &str) -> ConnectOptions {
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(8)
        .connect_timeout(Duration::from_secs(5))
        .acquire_timeout(Duration::from_secs(5))
        .sqlx_logging(false);
    #[cfg(feature = "storage-sqlite")]
    options.map_sqlx_sqlite_opts(|value| value.busy_timeout(Duration::from_secs(5)));
    options
}

async fn contract(url: &str) {
    let first = Database::connect(options(url)).await.unwrap();
    let second = Database::connect(options(url)).await.unwrap();
    SqlAuthStore::migrate(&first, super::TEXT_IDS)
        .await
        .unwrap();
    SqlAuthStore::migrate(&second, super::TEXT_IDS)
        .await
        .unwrap();
    let namespace = format!(
        "auth_test_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let one = Arc::new(SqlAuthStore::new(first.clone(), &namespace).await.unwrap());
    let two = Arc::new(SqlAuthStore::new(second.clone(), &namespace).await.unwrap());
    super::store::contract(one.clone(), two.clone()).await;
    concurrent_writers(one.clone(), two.clone()).await;
    same_second_activity(&first, one.clone(), &namespace).await;
    soft_deletion(&first, &namespace).await;
    audit_defaults(&first, &namespace).await;
    let auth = super::sessions(one, StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("restart-user"), LoginOptions::default())
        .await
        .unwrap();
    let isolated = SqlAuthStore::new(second.clone(), format!("{namespace}_other"))
        .await
        .unwrap();
    assert!(isolated
        .load(&token.session.id, token.session.created_at, false)
        .await
        .unwrap()
        .is_none());
    drop(auth);
    first.close().await.unwrap();
    let reopened = Database::connect(options(url)).await.unwrap();
    let auth = super::sessions(
        Arc::new(
            SqlAuthStore::new(reopened.clone(), &namespace)
                .await
                .unwrap(),
        ),
        StatefulAuthConfig::default(),
    );
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "restart-user");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::stateful::sql::shared_database_auth_contract",
            "--ignored",
        ])
        .env("KXED_AUTH_TEST_DATABASE_URL", url)
        .env("KXED_AUTH_CHILD_NAMESPACE", &namespace)
        .env("KXED_AUTH_CHILD_TOKEN", token.token.expose_secret())
        .status()
        .unwrap();
    assert!(status.success(), "authentication subprocess failed");
    let observer = super::sessions(two, StatefulAuthConfig::default());
    assert!(!observer.validate_identity(&identity).await.unwrap());
    assert!(!auth.validate_identity(&identity).await.unwrap());
    cleanup(&reopened, &namespace).await;
    second.close().await.unwrap();
    reopened.close().await.unwrap();
}

async fn concurrent_writers(one: Arc<SqlAuthStore>, two: Arc<SqlAuthStore>) {
    let first = super::sessions(one, StatefulAuthConfig::default());
    let second = super::sessions(two, StatefulAuthConfig::default());
    let short = LoginOptions {
        lifetime_seconds: Some(1),
        ..LoginOptions::default()
    };
    for index in 0..8 {
        for _ in 0..2 {
            first
                .issue_token(AuthPrincipal::new(format!("pruned-{index}")), short.clone())
                .await
                .unwrap();
        }
    }
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    // 新账户登录、替换过期记录的登录与后台清理同时写同一张表，任何一方都不能因锁冲突失败。
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..32 {
        let auth = if index % 2 == 0 {
            first.clone()
        } else {
            second.clone()
        };
        let subject = if index < 16 {
            format!("parallel-{index}")
        } else {
            format!("pruned-{}", index % 8)
        };
        tasks.spawn(async move {
            auth.issue_token(AuthPrincipal::new(subject), LoginOptions::default())
                .await
                .map(drop)
        });
    }
    let pruner = second.clone();
    tasks.spawn(async move { pruner.prune(10_000).await.map(drop) });
    while let Some(result) = tasks.join_next().await {
        result.unwrap().unwrap();
    }
    for index in 0..8 {
        assert_eq!(
            first
                .sessions(&format!("pruned-{index}"))
                .await
                .unwrap()
                .len(),
            2
        );
    }
}

async fn same_second_activity(
    database: &DatabaseConnection,
    store: Arc<SqlAuthStore>,
    namespace: &str,
) {
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("touch-user"), LoginOptions::default())
        .await
        .unwrap();
    let (id, now) = (&token.session.id, token.session.created_at);
    // PostgreSQL 每次 UPDATE 都写新元组并改变 xmin，值不变的改写也可见。
    let version = move || async move {
        if database.get_database_backend() != DbBackend::Postgres {
            return None;
        }
        let statement = Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT xmin::text AS version FROM kxed_auth_records WHERE namespace = $1 AND id = $2",
            [namespace.into(), id.as_str().into()],
        );
        let row = database.query_one_raw(statement).await.unwrap().unwrap();
        Some(row.try_get::<String>("", "version").unwrap())
    };
    let touched = store.load(id, now + 1, true).await.unwrap().unwrap();
    assert_eq!(touched.info.last_seen_at, now + 1);
    let before = version().await;
    let repeated = store.load(id, now + 1, true).await.unwrap().unwrap();
    assert_eq!(repeated.info.last_seen_at, now + 1);
    assert_eq!(version().await, before);
    store.load(id, now + 2, true).await.unwrap().unwrap();
    assert_eq!(
        store
            .load(id, now + 2, false)
            .await
            .unwrap()
            .unwrap()
            .info
            .last_seen_at,
        now + 2
    );
    if before.is_some() {
        assert_ne!(version().await, before);
    }
}

async fn soft_deletion(database: &DatabaseConnection, namespace: &str) {
    let namespace = format!("{namespace}_kept");
    let store = Arc::new(
        SqlAuthStore::new(database.clone(), &namespace)
            .await
            .unwrap(),
    );
    let config = StatefulAuthConfig {
        revoked_retention: std::time::Duration::from_secs(60),
        ..StatefulAuthConfig::default()
    };
    let auth = super::sessions(store.clone(), config);
    let short = LoginOptions {
        lifetime_seconds: Some(10),
        ..LoginOptions::default()
    };
    let token = auth
        .issue_token(AuthPrincipal::new("kept-user"), short)
        .await
        .unwrap();
    let (id, now) = (token.session.id.as_str(), token.session.created_at);
    let admin = Actor::new("admin", "root").unwrap();
    let revoked = as_actor(admin, auth.revoke("kept-user", RevokeScope::All)).await;
    assert_eq!(revoked.unwrap(), 1);
    assert!(store.load(id, now, false).await.unwrap().is_none());
    assert_eq!(auth.revoke("kept-user", RevokeScope::All).await.unwrap(), 0);
    let query = Query::select()
        .from("kxed_auth_records")
        .columns([
            "created_by_type",
            "created_by_id",
            "updated_by_type",
            "updated_by_id",
        ])
        .columns(["deleted_by_type", "deleted_by_id"])
        .and_where(Expr::col("namespace").eq(namespace.as_str()))
        .and_where(Expr::col("id").eq(id))
        .and_where(Expr::col("created_at").is_not_null())
        .and_where(Expr::col("deleted_at").is_not_null())
        .to_owned();
    let row = database.query_one(&query).await.unwrap().unwrap();
    let pair = |kind: &str, id: &str| {
        let text = |column: &str| row.try_get::<String>("", column).unwrap();
        (text(kind), text(id))
    };
    let created = ("user".to_owned(), "kept-user".to_owned());
    let deleted = ("admin".to_owned(), "root".to_owned());
    assert_eq!(pair("created_by_type", "created_by_id"), created);
    assert_eq!(pair("updated_by_type", "updated_by_id"), deleted);
    assert_eq!(pair("deleted_by_type", "deleted_by_id"), deleted);
    // 撤销后的记录保留到保留期结束，既不随原到期时刻提前清理，也不延续到原到期。
    assert_eq!(store.prune(now + 30, 10).await.unwrap(), 0);
    assert_eq!(store.prune(now + 120, 10).await.unwrap(), 1);
    assert!(database.query_one(&query).await.unwrap().is_none());
    cleanup(database, &namespace).await;
}

/// 迁移建出的审计列默认值必须是 UTC 当前时刻；TiDB 的默认值走会话时区，上界改用与会话时区无关的 `UTC_TIMESTAMP`。
async fn audit_defaults(database: &DatabaseConnection, namespace: &str) {
    let namespace = format!("{namespace}_defaults");
    let store = Arc::new(
        SqlAuthStore::new(database.clone(), &namespace)
            .await
            .unwrap(),
    );
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let principal = AuthPrincipal::new("stamped-user");
    auth.issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    let query = Query::insert()
        .into_table("kxed_auth_subjects")
        .columns(["namespace", "account"])
        .values_panic([namespace.as_str().into(), "defaulted".into()])
        .to_owned();
    database.execute(&query).await.unwrap();
    let upper = match store.dialect() {
        SqlDialect::TiDb => "UTC_TIMESTAMP(6)",
        dialect => now_expr(dialect),
    };
    let query = Query::select()
        .expr_as(Expr::cust("COUNT(*)"), "count")
        .from_as("kxed_auth_subjects", "a")
        .from_as("kxed_auth_subjects", "b")
        .and_where(Expr::col(("a", "namespace")).eq(namespace.as_str()))
        .and_where(Expr::col(("a", "account")).ne("defaulted"))
        .and_where(Expr::col(("b", "namespace")).eq(namespace.as_str()))
        .and_where(Expr::col(("b", "account")).eq("defaulted"))
        .and_where(Expr::col(("b", "created_at")).gte(Expr::col(("a", "created_at"))))
        .and_where(Expr::col(("b", "created_at")).lte(Expr::cust(upper)))
        .and_where(Expr::col(("b", "updated_at")).is_not_null())
        .and_where(Expr::col(("b", "created_by_id")).eq(""))
        .to_owned();
    let row = database.query_one(&query).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "count").unwrap(), 1);
    cleanup(database, &namespace).await;
}

async fn cleanup(database: &DatabaseConnection, namespace: &str) {
    for table in ["kxed_auth_records", "kxed_auth_subjects"] {
        let query = Query::delete()
            .from_table(table)
            .and_where(Expr::col("namespace").eq(namespace))
            .to_owned();
        database.execute(&query).await.unwrap();
    }
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_connections_share_revocation_and_survive_reopen() {
    let name = format!(
        "kxed-auth-{}-{}.sqlite",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let path = std::env::temp_dir().join(name);
    contract(&format!("sqlite://{}?mode=rwc", path.display())).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_auth_contract() {
    let url =
        std::env::var("KXED_AUTH_TEST_DATABASE_URL").expect("set KXED_AUTH_TEST_DATABASE_URL");
    if let Ok(namespace) = std::env::var("KXED_AUTH_CHILD_NAMESPACE") {
        let token = std::env::var("KXED_AUTH_CHILD_TOKEN").unwrap();
        let database = Database::connect(options(&url)).await.unwrap();
        let auth = super::sessions(
            Arc::new(
                SqlAuthStore::new(database.clone(), namespace)
                    .await
                    .unwrap(),
            ),
            StatefulAuthConfig::default(),
        );
        let identity = auth.authenticate_token(&token).await.unwrap();
        assert_eq!(identity.subject(), "restart-user");
        assert!(auth.revoke_current(&identity).await.unwrap());
        database.close().await.unwrap();
        return;
    }
    assert!(
        url.starts_with("postgres://")
            || url.starts_with("postgresql://")
            || url.starts_with("mysql://")
    );
    contract(&url).await;
}
