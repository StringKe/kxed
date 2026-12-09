//! 管理面的账户查询、停用与删除。认证不做邮件，运维靠这里按用户名找到账户 id，并停用或删除不再使用的账户。

use super::limits::{account_bucket, reauth_bucket};
use super::tables::{login_limit, membership, recovery_code, user};
use super::username::{escape_like, normalized, LIKE_ESCAPE};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{AccountError, AccountRecord, MembershipChange};
use sea_orm::sea_query::{Expr, ExprTrait, LikeExpr};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, EntityTrait, Order,
    QueryFilter, QueryOrder, QuerySelect, Select, SqlErr, Statement, TransactionTrait, Value,
};

/// PostgreSQL 上按字节比较与排序的用户名，与迁移里 `idx_fly_users_username_bytes` 的索引表达式一致，查询才用得上它。
const BYTEWISE_USERNAME: &str = r#""fly_users"."username" COLLATE "C""#;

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

pub(super) fn record(row: user::Model) -> AccountRecord {
    AccountRecord {
        id: row.id,
        username: row.username,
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
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(normalized(username)))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(record))
    }

    /// 按账户 id 读，不经用户名规整。
    pub async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        let found = user::Entity::find_by_id(user)
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(record))
    }

    /// 停用或不存在的账户为 `None`。
    pub async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        let found = user::Entity::find_by_id(user)
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.filter(|row| !row.disabled).map(|row| row.stamp))
    }

    /// 按 id 升序、从 `after` 之后取至多 `limit` 个：账户表可以很大，一次只读一页。
    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.page_of_users(user::Entity::find(), after, limit).await
    }

    /// `prefix` 与存下的用户名同样规整后按前缀匹配，两侧都已转小写，SQLite 的 LIKE 不分 ASCII 大小写、其余后端区分，结论相同。
    /// 区间 `[prefix, 后继)` 与排序都按字节序，索引的区间扫描直接给出顺序并在 LIMIT 处停下。
    /// 用户名列在 SQLite、MySQL 与 TiDB 上按字节比较，用唯一索引；PostgreSQL 的缺省排序规则不是字节序，比较与排序写成 `COLLATE "C"`，走迁移建的同一表达式索引。
    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let prefix = normalized(prefix);
        let pattern = format!("{}%", escape_like(&prefix));
        let username = Expr::col(user::Column::Username.as_column_ref());
        let bytes = match self.db.get_database_backend() {
            DbBackend::Postgres => Expr::cust(BYTEWISE_USERNAME),
            _ => username.clone(),
        };
        let mut query = user::Entity::find()
            .filter(username.like(LikeExpr::new(pattern).escape(LIKE_ESCAPE)))
            .filter(bytes.clone().gte(prefix.as_str()));
        if let Some(end) = successor(&prefix) {
            query = query.filter(bytes.clone().lt(end));
        }
        if let Some(after) = after {
            query = query.filter(bytes.clone().gt(after));
        }
        let rows = query
            .order_by(bytes, Order::Asc)
            .limit(limit)
            .all(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(record).collect())
    }

    async fn page_of_users(
        &self,
        query: Select<user::Entity>,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let mut query = query.order_by_asc(user::Column::Id);
        if let Some(after) = after {
            query = query.filter(user::Column::Id.gt(after));
        }
        let rows = query
            .limit(limit)
            .all(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(record).collect())
    }

    /// 停用与换安全戳同一条 UPDATE：登录被拒的同时，已有 session 与进行到一半的两步验证挑战在下一次校验时失效。
    /// 启用不换戳，停用前的 session 不会复活。账户不存在返回 `NotFound`。
    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        // 启用一个已启用的账户不改任何列，受影响行数不能当作存在性，单独判定。
        self.user(user).await?;
        let mut update = user::Entity::update_many()
            .col_expr(user::Column::Disabled, Expr::val(disabled))
            .filter(user::Column::Id.eq(user));
        if disabled {
            let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
            update = update.col_expr(user::Column::Stamp, Expr::val(stamp));
        }
        update.exec(&self.db).await.map(drop).map_err(unavailable)
    }

    /// 账户行、成员关系、恢复码与这个账户的失败计数在一个事务里删除，用户名随即可以重新开户。账户不存在返回 `NotFound`，业务表经外键引用它时返回 `Referenced`、什么都不删。
    /// 认证记录不在这几张表里：账户行没了，validator 在下一次校验时让它们失效，`fly user delete` 另外按 `RevokeScope::All` 立即撤销。
    pub async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        let memberships = if self.membership_hook.is_some() {
            membership::Entity::find()
                .filter(membership::Column::UserId.eq(user))
                .all(&self.db)
                .await
                .map_err(unavailable)?
        } else {
            Vec::new()
        };
        let txn = self.db.begin().await.map_err(unavailable)?;
        remove(&txn, user).await?;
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

    /// 在应用自己的事务里删账户，与业务行的删除一起提交或回滚；事务用 `ctx.db()?.begin_write().await?` 开，开在别的库上返回 `WrongDatabase`、什么都不删；TiDB 两个集群上的同名库无法区分，由部署保证。
    /// 其余结局同 [`Self::delete_user`]，不撤销认证记录。
    pub async fn delete_user_within(
        &self,
        txn: &DatabaseTransaction,
        user: i64,
    ) -> Result<(), AccountError> {
        self.same_database(txn).await?;
        remove(txn, user).await
    }

    /// 别的库里没有账户表时删除报存储不可用，有同名表时会静默删错行；两种都是配置错误，重试不会成功。
    async fn same_database(&self, txn: &DatabaseTransaction) -> Result<(), AccountError> {
        if txn.get_database_backend() == self.db.get_database_backend() {
            let table = self.table_identity().await?;
            let tidb = table
                .as_deref()
                .is_some_and(|table| table.starts_with(TIDB));
            let caller = caller_identity(txn, tidb).await.map_err(unavailable)?;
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

    /// 表还没建时 PostgreSQL 取不到 OID、TiDB 取不到 `TIDB_TABLE_ID`，这时不缓存，迁移之后的调用再从池里查。
    pub(super) async fn table_identity(&self) -> Result<Option<String>, AccountError> {
        if let Some(known) = self.table.get() {
            return Ok(known.clone());
        }
        let found = identity_of(&self.db).await.map_err(unavailable)?;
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

const TABLE: &str = "fly_users";
const TIDB: &str = "tidb:";
// 复制自 kxed-core 的 `table_identity`（Fly 不依赖 kxed-core），两侧用例逐字核对 core 同目录的 `table_identity.txt`。
const POSTGRES_TABLE: &str = "SELECT concat(current_database(), '/', (SELECT system_identifier FROM pg_control_system()), '/', to_regclass($1)::oid)";
const TIDB_TABLE: &str = "SELECT CAST(CONCAT('tidb:', DATABASE(), '/', TIDB_TABLE_ID) AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?";
const MYSQL_TABLE: &str = "SELECT CAST(CONCAT('mysql:', @@server_uuid, '/', DATABASE()) AS CHAR)";
const SQLITE_FILE: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";
const VERSION: &str = "SELECT CAST(VERSION() AS CHAR)";

/// `fly_users` 的身份，与 auth 账户表、Task `.within` 同一比法：PostgreSQL 取库名、`system_identifier` 与表 OID，MySQL 取 `@@server_uuid` 与当前库，TiDB 的 `server_uuid` 是固定全零值，改取库名与 `TIDB_TABLE_ID`，两个集群上的同名库无法区分；SQLite 取主库文件。
/// 内存 SQLite 与没选库的连接返回 `None`。
async fn identity_of<C: ConnectionTrait>(db: &C) -> Result<Option<String>, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return caller_identity(db, false).await;
    }
    let version = first_text(db, Statement::from_string(DbBackend::MySql, VERSION)).await?;
    let tidb = version.is_some_and(|version| version.contains("TiDB"));
    caller_identity(db, tidb).await
}

/// 调用方一侧按已缓存身份的 `tidb:` 前缀选查询，只发一条。
async fn caller_identity<C: ConnectionTrait>(db: &C, tidb: bool) -> Result<Option<String>, DbErr> {
    let backend = db.get_database_backend();
    let table = [Value::from(TABLE)];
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

async fn remove<C: ConnectionTrait>(db: &C, user: i64) -> Result<(), AccountError> {
    let deleted = user::Entity::delete_by_id(user)
        .exec(db)
        .await
        .map_err(referenced_or_unavailable)?;
    if deleted.rows_affected != 1 {
        return Err(AccountError::NotFound);
    }
    membership::Entity::delete_many()
        .filter(membership::Column::UserId.eq(user))
        .exec(db)
        .await
        .map_err(unavailable)?;
    recovery_code::Entity::delete_many()
        .filter(recovery_code::Column::UserId.eq(user))
        .exec(db)
        .await
        .map_err(unavailable)?;
    login_limit::Entity::delete_many()
        .filter(login_limit::Column::Bucket.is_in([account_bucket(user), reauth_bucket(user)]))
        .exec(db)
        .await
        .map(drop)
        .map_err(unavailable)
}

/// 外键冲突说明业务表还有行引用这个账户，重试不会成功，按冲突而不是存储故障报出。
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

    /// 后继跳过代理区，末字符已是最大码位时进位到前一个字符；空前缀没有上界。
    #[test]
    fn the_prefix_successor_bounds_every_extension() {
        assert_eq!(successor("al").as_deref(), Some("am"));
        assert_eq!(successor("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(successor("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(successor("\u{10FFFF}"), None);
        assert_eq!(successor(""), None);
    }

    /// 与 kxed-core `table_identity` 的用例核对同一份清单：core 改了比法而这里没跟上时，这条用例失败。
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
