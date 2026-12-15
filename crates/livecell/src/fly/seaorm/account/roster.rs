//! 管理面的账户查询、停用与删除。

use super::limits::{account_bucket, reauth_bucket};
use super::sorting::{after_expr, sql_order};
use super::tables::{
    decode_row, AccountTables, LoginLimitCol, MembershipCol, MembershipRow, RecoveryCodeCol,
    UserCol, UserRow,
};
use super::username::{escape_like, normalized, LIKE_ESCAPE};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    parse_id_cursor, AccountError, AccountRecord, MembershipChange, UserListSort, UserSortColumn,
};
use sea_orm::sea_query::{Expr, ExprTrait, LikeExpr, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, SqlErr, TransactionTrait};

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
        let after = after.map(|id| id.to_string());
        self.list_users_sorted(UserListSort::id_asc(), after.as_deref(), limit)
            .await
    }

    /// 按指定索引列与方向列出账户：`Id` 走主键正/反向扫描，`Username` 走唯一用户名索引正/反向扫描。
    pub async fn list_users_sorted(
        &self,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let order = sql_order(sort.direction);
        let mut query = Query::select();
        query
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .limit(limit);
        match sort.column {
            UserSortColumn::Id => {
                if let Some(cursor) = after.map(parse_id_cursor).transpose()? {
                    query.and_where(after_expr(
                        sort.direction,
                        Expr::col(UserCol::Id),
                        Expr::val(cursor),
                    ));
                }
                query.order_by(UserCol::Id, order);
            }
            UserSortColumn::Username => {
                let bytes = self.username_bytes_expr();
                if let Some(cursor) = after {
                    query.and_where(after_expr(sort.direction, bytes.clone(), Expr::val(cursor)));
                }
                query.order_by_expr(bytes, order);
            }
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
        self.list_users_by_prefix_sorted(prefix, UserListSort::username_asc(), after, limit)
            .await
    }

    /// `prefix` 与存下的用户名同样规整后按前缀过滤，并按指定列与方向执行游标分页。
    pub async fn list_users_by_prefix_sorted(
        &self,
        prefix: &str,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let prefix = normalized(prefix);
        let pattern = format!("{}%", escape_like(&prefix));
        let username = Expr::col((self.tables.users_iden(), UserCol::Username));
        let bytes = self.username_bytes_expr();
        let order = sql_order(sort.direction);
        let mut query = Query::select();
        query
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .and_where(username.like(LikeExpr::new(pattern).escape(LIKE_ESCAPE)))
            .and_where(bytes.clone().gte(prefix.as_str()));
        if let Some(end) = successor(&prefix) {
            query.and_where(bytes.clone().lt(end));
        }
        match sort.column {
            UserSortColumn::Username => {
                if let Some(cursor) = after {
                    query.and_where(after_expr(sort.direction, bytes.clone(), Expr::val(cursor)));
                }
                query.order_by_expr(bytes, order);
            }
            UserSortColumn::Id => {
                if let Some(cursor) = after.map(parse_id_cursor).transpose()? {
                    query.and_where(after_expr(
                        sort.direction,
                        Expr::col(UserCol::Id),
                        Expr::val(cursor),
                    ));
                }
                query.order_by(UserCol::Id, order);
            }
        }
        query.limit(limit);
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
    del_limits.from_table(tables.login_limits_iden()).and_where(
        Expr::col(LoginLimitCol::Bucket).is_in([account_bucket(user), reauth_bucket(user)]),
    );
    db.execute(&del_limits).await.map(drop).map_err(unavailable)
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
    use super::successor;

    #[test]
    fn the_prefix_successor_bounds_every_extension() {
        assert_eq!(successor("al").as_deref(), Some("am"));
        assert_eq!(successor("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(successor("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(successor("\u{10FFFF}"), None);
        assert_eq!(successor(""), None);
    }
}
