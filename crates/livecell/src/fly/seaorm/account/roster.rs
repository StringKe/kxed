//! 管理面的账户查询、停用与删除。

use super::limits::{account_bucket, reauth_bucket};
use super::tables::{
    decode_row, AccountTables, LoginLimitCol, MembershipCol, MembershipRow, RecoveryCodeCol,
    UserCol, UserRow,
};
use super::username::{escape_like, normalized, LIKE_ESCAPE};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{AccountError, AccountRecord, MembershipChange};
use sea_orm::sea_query::{Expr, ExprTrait, LikeExpr, Order, Query};
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, SqlErr, Statement, TransactionTrait,
    Value,
};

/// 以 `prefix` 开头的字符串都小于它的后继：末字符换成下一个码位，末字符已是最大码位时去掉再进位。UTF-8 的字节序就是码位序。
fn successor(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        let next = match last as u32 + 1 {
            0xD800 => 0xE000,
            next => next,
        };
        if let Some(next) = char::from_u32(next) {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

pub(super) fn record(row: UserRow) -> AccountRecord {
    AccountRecord {
        id: row.id,
        identifier: row.username,
        identifiers: Vec::new(),
        display_name: row.display_name,
        disabled: row.disabled,
        totp_enabled: row.totp_secret.is_some(),
    }
}

impl SeaOrmAccountService {
    /// 与 [`Self::find_user_id`] 同样按规整后的用户名查找。
    pub async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        let query = Query::select()
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .and_where(Expr::col(UserCol::Username).eq(normalized(username)))
            .to_owned();
        let found: Option<UserRow> = self
            .db
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .map(decode_row)
            .transpose()
            .map_err(unavailable)?;
        Ok(found.map(record))
    }

    /// 按账户 id 读，不经用户名规整。
    pub async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        Ok(self.find_user_row(user).await?.map(record))
    }

    /// 停用或不存在的账户为 `None`。
    pub async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        let found = self.find_user_row(user).await?;
        Ok(found.filter(|row| !row.disabled).map(|row| row.stamp))
    }

    /// 按 id 升序、从 `after` 之后取至多 `limit` 个。
    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let mut query = Query::select();
        query
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .order_by(UserCol::Id, Order::Asc)
            .limit(limit);
        if let Some(after) = after {
            query.and_where(Expr::col(UserCol::Id).gt(after));
        }
        let rows: Vec<UserRow> = self
            .db
            .query_all(&query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(record).collect())
    }

    /// `prefix` 与存下的用户名同样规整后按前缀匹配。
    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let prefix = normalized(prefix);
        let pattern = format!("{}%", escape_like(&prefix));
        let username = Expr::col(UserCol::Username);
        let bytes = match self.db.get_database_backend() {
            DbBackend::Postgres => {
                Expr::cust(format!(r#""{}"."username" COLLATE "C""#, self.tables.users))
            }
            _ => username.clone(),
        };
        let mut query = Query::select();
        query
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .and_where(username.like(LikeExpr::new(pattern).escape(LIKE_ESCAPE)))
            .and_where(bytes.clone().gte(prefix.as_str()));
        if let Some(end) = successor(&prefix) {
            query.and_where(bytes.clone().lt(end));
        }
        if let Some(after) = after {
            query.and_where(bytes.clone().gt(after));
        }
        query.order_by_expr(bytes, Order::Asc).limit(limit);
        let rows: Vec<UserRow> = self
            .db
            .query_all(&query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(record).collect())
    }

    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        self.user(user).await?;
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::Disabled, disabled)
            .and_where(Expr::col(UserCol::Id).eq(user));
        if disabled {
            let stamp = new_stamp()?;
            update.value(UserCol::Stamp, stamp);
        }
        self.db
            .execute(&update)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    pub async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        let memberships = if self.membership_hook.is_some() {
            let query = Query::select()
                .columns([
                    MembershipCol::UserId,
                    MembershipCol::TenantId,
                    MembershipCol::Role,
                ])
                .from(self.tables.memberships_iden())
                .and_where(Expr::col(MembershipCol::UserId).eq(user))
                .to_owned();
            self.db
                .query_all(&query)
                .await
                .map_err(unavailable)?
                .into_iter()
                .map(decode_row::<MembershipRow>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(unavailable)?
        } else {
            Vec::new()
        };
        let txn = self.db.begin().await.map_err(unavailable)?;
        remove(&txn, &self.tables, user).await?;
        txn.commit().await.map_err(unavailable)?;
        for row in memberships {
            self.notify_membership(MembershipChange::Removed {
                user_id: user,
                tenant_id: row.tenant_id,
                previous_role: row.role,
                previous_role_still_held: false,
            })
            .await;
        }
        Ok(())
    }

    pub async fn delete_user_within(
        &self,
        txn: &DatabaseTransaction,
        user: i64,
    ) -> Result<(), AccountError> {
        self.same_database(txn).await?;
        remove(txn, &self.tables, user).await
    }

    async fn same_database(&self, txn: &DatabaseTransaction) -> Result<(), AccountError> {
        if txn.get_database_backend() == self.db.get_database_backend() {
            let table = self.table_identity().await?;
            let tidb = table
                .as_deref()
                .is_some_and(|table| table.starts_with(TIDB));
            let caller = caller_identity(txn, &self.tables.users, tidb)
                .await
                .map_err(unavailable)?;
            let same = match (table, caller) {
                (Some(table), Some(caller)) => table == caller,
                (None, None) => txn.get_database_backend() == DbBackend::Sqlite,
                _ => false,
            };
            if same {
                return Ok(());
            }
        }
        tracing::warn!(
            target: "kxed::livecell",
            "Fly account deletion inside the caller's transaction was refused; the transaction is on another database than the account table"
        );
        Err(AccountError::WrongDatabase)
    }

    pub(super) async fn table_identity(&self) -> Result<Option<String>, AccountError> {
        if let Some(known) = self.table.get() {
            return Ok(known.clone());
        }
        let found = identity_of(&self.db, &self.tables.users)
            .await
            .map_err(unavailable)?;
        let settled = match self.db.get_database_backend() {
            DbBackend::Postgres => found.as_deref().is_some_and(|found| !found.ends_with('/')),
            DbBackend::MySql => found.is_some(),
            _ => true,
        };
        if settled {
            let _ = self.table.set(found.clone());
        }
        Ok(found)
    }
}

const TIDB: &str = "tidb:";
// 复制自 kxed-core 的 `table_identity`（Fly 不依赖 kxed-core），两侧用例逐字核对 core 同目录的 `table_identity.txt`。
const POSTGRES_TABLE: &str = "SELECT concat(current_database(), '/', (SELECT system_identifier FROM pg_control_system()), '/', to_regclass($1)::oid)";
const TIDB_TABLE: &str = "SELECT CAST(CONCAT('tidb:', DATABASE(), '/', TIDB_TABLE_ID) AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?";
const MYSQL_TABLE: &str = "SELECT CAST(CONCAT('mysql:', @@server_uuid, '/', DATABASE()) AS CHAR)";
const SQLITE_FILE: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";
const VERSION: &str = "SELECT CAST(VERSION() AS CHAR)";

async fn identity_of<C: ConnectionTrait>(db: &C, users_table: &str) -> Result<Option<String>, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return caller_identity(db, users_table, false).await;
    }
    let version = first_text(db, Statement::from_string(DbBackend::MySql, VERSION)).await?;
    let tidb = version.is_some_and(|version| version.contains("TiDB"));
    caller_identity(db, users_table, tidb).await
}

async fn caller_identity<C: ConnectionTrait>(
    db: &C,
    users_table: &str,
    tidb: bool,
) -> Result<Option<String>, DbErr> {
    let backend = db.get_database_backend();
    let table = [Value::from(users_table)];
    let statement = match backend {
        DbBackend::Postgres => Statement::from_sql_and_values(backend, POSTGRES_TABLE, table),
        DbBackend::MySql if tidb => Statement::from_sql_and_values(backend, TIDB_TABLE, table),
        DbBackend::MySql => Statement::from_string(backend, MYSQL_TABLE),
        _ => Statement::from_string(backend, SQLITE_FILE),
    };
    first_text(db, statement).await
}

async fn first_text<C: ConnectionTrait>(
    db: &C,
    statement: Statement,
) -> Result<Option<String>, DbErr> {
    let identity = match db.query_one_raw(statement).await? {
        Some(row) => row.try_get_by_index::<Option<String>>(0)?,
        None => None,
    };
    Ok(identity.filter(|identity| !identity.is_empty()))
}

async fn remove<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    user: i64,
) -> Result<(), AccountError> {
    let mut del_user = Query::delete();
    del_user
        .from_table(tables.users_iden())
        .and_where(Expr::col(UserCol::Id).eq(user));
    let deleted = db
        .execute(&del_user)
        .await
        .map_err(referenced_or_unavailable)?;
    if deleted.rows_affected() != 1 {
        return Err(AccountError::NotFound);
    }
    let mut del_memberships = Query::delete();
    del_memberships
        .from_table(tables.memberships_iden())
        .and_where(Expr::col(MembershipCol::UserId).eq(user));
    db.execute(&del_memberships).await.map_err(unavailable)?;

    let mut del_codes = Query::delete();
    del_codes
        .from_table(tables.recovery_codes_iden())
        .and_where(Expr::col(RecoveryCodeCol::UserId).eq(user));
    db.execute(&del_codes).await.map_err(unavailable)?;

    let mut del_limits = Query::delete();
    del_limits
        .from_table(tables.login_limits_iden())
        .and_where(Expr::col(LoginLimitCol::Bucket).is_in([account_bucket(user), reauth_bucket(user)]));
    db.execute(&del_limits)
        .await
        .map(drop)
        .map_err(unavailable)
}

fn referenced_or_unavailable(error: DbErr) -> AccountError {
    if matches!(
        error.sql_err(),
        Some(SqlErr::ForeignKeyConstraintViolation(_))
    ) {
        AccountError::Referenced
    } else {
        unavailable(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{successor, MYSQL_TABLE, POSTGRES_TABLE, SQLITE_FILE, TIDB_TABLE, VERSION};

    #[test]
    fn the_prefix_successor_bounds_every_extension() {
        assert_eq!(successor("al").as_deref(), Some("am"));
        assert_eq!(successor("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(successor("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(successor("\u{10FFFF}"), None);
        assert_eq!(successor(""), None);
    }

    #[test]
    fn the_identity_queries_match_the_core_list() {
        let list = include_str!(
            "../../../../../../crates/core/src/handler/error/database/table_identity.txt"
        );
        let listed: Vec<(&str, &str)> = list
            .lines()
            .map(|line| line.split_once(' ').expect("`<name> <sql>`"))
            .collect();
        let used = [
            ("postgres", POSTGRES_TABLE),
            ("tidb", TIDB_TABLE),
            ("mysql", MYSQL_TABLE),
            ("sqlite", SQLITE_FILE),
            ("version", VERSION),
        ];
        assert_eq!(listed, used);
    }
}
