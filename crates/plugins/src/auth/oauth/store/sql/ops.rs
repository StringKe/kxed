use super::unavailable;
use crate::auth::oauth::store::{
    validate_external_key, validate_link, validate_scope, validate_subject,
};
use crate::auth::oauth::{OAuthError, OAuthIdentityLink};
use crate::seaorm::{ErrorCause, SqlDialect};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, LockType, Order, Query};
use sea_orm::{ConnectionTrait, DbErr, QueryResult, SqliteTransactionMode, TransactionOptions};

pub(super) async fn find_by_external_on(
    conn: &impl ConnectionTrait,
    table: Alias,
    scope: &str,
    provider: &str,
    external_sub: &str,
) -> Result<Option<OAuthIdentityLink>, OAuthError> {
    validate_scope(scope)?;
    validate_external_key(provider, external_sub)?;
    let query = Query::select()
        .from(table)
        .columns([
            "subject",
            "provider",
            "external_sub",
            "email",
            "email_verified",
            "profile",
            "linked_at",
        ])
        .and_where(Expr::col("scope").eq(scope))
        .and_where(Expr::col("provider").eq(provider))
        .and_where(Expr::col("external_sub").eq(external_sub))
        .to_owned();
    let row = conn.query_one(&query).await.map_err(unavailable)?;
    row.map(decode_link).transpose()
}

pub(super) async fn list_by_subject_on(
    conn: &impl ConnectionTrait,
    table: Alias,
    scope: &str,
    subject: &str,
) -> Result<Vec<OAuthIdentityLink>, OAuthError> {
    validate_scope(scope)?;
    validate_subject(subject)?;
    let query = Query::select()
        .from(table)
        .columns([
            "subject",
            "provider",
            "external_sub",
            "email",
            "email_verified",
            "profile",
            "linked_at",
        ])
        .and_where(Expr::col("scope").eq(scope))
        .and_where(Expr::col("subject").eq(subject))
        .order_by("linked_at", Order::Asc)
        .order_by("provider", Order::Asc)
        .order_by("external_sub", Order::Asc)
        .to_owned();
    let rows = conn.query_all(&query).await.map_err(unavailable)?;
    rows.into_iter().map(decode_link).collect()
}

pub(super) async fn link_on(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: Alias,
    scope: &str,
    link: OAuthIdentityLink,
) -> Result<(), OAuthError> {
    validate_scope(scope)?;
    let profile_json = validate_link(&link)?;
    let verified_flag: i16 = i16::from(link.email_verified);
    let mut select = Query::select()
        .from(table.clone())
        .column("subject")
        .and_where(Expr::col("scope").eq(scope))
        .and_where(Expr::col("provider").eq(link.provider.as_str()))
        .and_where(Expr::col("external_sub").eq(link.external_sub.as_str()))
        .to_owned();
    if dialect != SqlDialect::Sqlite {
        select.lock(LockType::Update);
    }
    if let Some(existing) = conn.query_one(&select).await.map_err(unavailable)? {
        let owner: String = existing.try_get("", "subject").map_err(unavailable)?;
        if owner != link.subject {
            return Err(OAuthError::AlreadyLinked);
        }
        let update = Query::update()
            .table(table)
            .value("email", link.email)
            .value("email_verified", verified_flag)
            .value("profile", profile_json)
            .value("linked_at", link.linked_at)
            .and_where(Expr::col("scope").eq(scope))
            .and_where(Expr::col("provider").eq(link.provider.as_str()))
            .and_where(Expr::col("external_sub").eq(link.external_sub.as_str()))
            .and_where(Expr::col("subject").eq(link.subject.as_str()))
            .to_owned();
        conn.execute(&update).await.map_err(unavailable)?;
        return Ok(());
    }
    let insert = Query::insert()
        .into_table(table)
        .columns([
            "id",
            "scope",
            "provider",
            "external_sub",
            "subject",
            "email",
            "email_verified",
            "profile",
            "linked_at",
        ])
        .values_panic([
            kxed_utils::id::next_id_i64().into(),
            scope.into(),
            link.provider.into(),
            link.external_sub.into(),
            link.subject.into(),
            link.email.into(),
            verified_flag.into(),
            profile_json.into(),
            link.linked_at.into(),
        ])
        .to_owned();
    if let Err(error) = conn.execute(&insert).await {
        if is_unique_violation(&error) {
            return Err(OAuthError::AlreadyLinked);
        }
        return Err(unavailable(error));
    }
    Ok(())
}

pub(super) struct UnlinkTarget<'a> {
    pub(super) scope: &'a str,
    pub(super) subject: &'a str,
    pub(super) provider: &'a str,
    pub(super) external_sub: &'a str,
    pub(super) has_other_login_factor: bool,
}

pub(super) async fn unlink_on(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: Alias,
    target: UnlinkTarget<'_>,
) -> Result<(), OAuthError> {
    let UnlinkTarget {
        scope,
        subject,
        provider,
        external_sub,
        has_other_login_factor,
    } = target;
    validate_scope(scope)?;
    validate_subject(subject)?;
    validate_external_key(provider, external_sub)?;
    // 事务内锁定该主体在当前域的全部绑定行，避免并发解绑绕过最后登录因子防自锁检查。
    let mut select = Query::select()
        .from(table.clone())
        .columns(["provider", "external_sub"])
        .and_where(Expr::col("scope").eq(scope))
        .and_where(Expr::col("subject").eq(subject))
        .to_owned();
    if dialect != SqlDialect::Sqlite {
        select.lock(LockType::Update);
    }
    let rows = conn.query_all(&select).await.map_err(unavailable)?;
    let mut found = false;
    for row in &rows {
        let row_provider: String = row.try_get("", "provider").map_err(unavailable)?;
        let row_external_sub: String = row.try_get("", "external_sub").map_err(unavailable)?;
        if row_provider == provider && row_external_sub == external_sub {
            found = true;
        }
    }
    if !found {
        return Err(OAuthError::NotFound);
    }
    if !has_other_login_factor && rows.len() <= 1 {
        return Err(OAuthError::LastLoginFactor);
    }
    let delete = Query::delete()
        .from_table(table)
        .and_where(Expr::col("scope").eq(scope))
        .and_where(Expr::col("subject").eq(subject))
        .and_where(Expr::col("provider").eq(provider))
        .and_where(Expr::col("external_sub").eq(external_sub))
        .to_owned();
    conn.execute(&delete).await.map_err(unavailable)?;
    Ok(())
}

fn decode_link(row: QueryResult) -> Result<OAuthIdentityLink, OAuthError> {
    let profile_text: String = row.try_get("", "profile").map_err(unavailable)?;
    let profile = serde_json::from_str(&profile_text).map_err(|_| {
        OAuthError::storage_unavailable("stored OAuth identity profile is not valid JSON")
    })?;
    let verified_flag: i16 = row.try_get("", "email_verified").map_err(unavailable)?;
    Ok(OAuthIdentityLink {
        subject: row.try_get("", "subject").map_err(unavailable)?,
        provider: row.try_get("", "provider").map_err(unavailable)?,
        external_sub: row.try_get("", "external_sub").map_err(unavailable)?,
        email: row.try_get("", "email").map_err(unavailable)?,
        email_verified: verified_flag != 0,
        profile,
        linked_at: row.try_get("", "linked_at").map_err(unavailable)?,
    })
}

fn is_unique_violation(error: &DbErr) -> bool {
    let cause = ErrorCause::of(error);
    matches!(
        cause.code.as_deref(),
        Some("23505" | "23000" | "2067" | "1555")
    )
}

/// MySQL/TiDB 不发送 `SET TRANSACTION ISOLATION LEVEL`（`link`/`unlink` 已用 `SELECT ... FOR UPDATE` 当前读）。
pub(super) fn oauth_write_options(dialect: SqlDialect) -> TransactionOptions {
    match dialect {
        SqlDialect::Sqlite => TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        },
        SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Postgres => {
            TransactionOptions::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::oauth_write_options;
    use kxed_core::audit::SqlDialect;

    #[test]
    fn mysql_and_tidb_oauth_writes_never_set_transaction_isolation() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let options = oauth_write_options(dialect);
            assert_eq!(options.isolation_level, None, "{dialect:?}");
            assert_eq!(options.access_mode, None, "{dialect:?}");
        }
    }
}
