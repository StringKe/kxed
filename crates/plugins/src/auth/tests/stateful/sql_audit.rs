use crate::auth::{
    AuthPrincipal, AuthStore, LoginOptions, RevokeScope, SqlAuthStore, StatefulAuthConfig,
};
use kxed_core::audit::{now_expr, within_actor, Actor, SqlDialect};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use std::sync::Arc;

pub(super) async fn soft_deletion(database: &DatabaseConnection, namespace: &str) {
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
        lifetime_secs: Some(10),
        ..LoginOptions::default()
    };
    let token = auth
        .issue_token(AuthPrincipal::new("kept-user"), short)
        .await
        .unwrap();
    let (id, now) = (token.session.id.as_str(), token.session.created_at);
    let admin = Actor::new("admin", "root").unwrap();
    let revoked = within_actor(admin, auth.revoke("kept-user", RevokeScope::All)).await;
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
pub(super) async fn audit_defaults(database: &DatabaseConnection, namespace: &str) {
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

pub(super) async fn cleanup(database: &DatabaseConnection, namespace: &str) {
    for table in ["kxed_auth_records", "kxed_auth_subjects"] {
        let query = Query::delete()
            .from_table(table)
            .and_where(Expr::col("namespace").eq(namespace))
            .to_owned();
        database.execute(&query).await.unwrap();
    }
}
