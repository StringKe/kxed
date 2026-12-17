//! 管理面的租户成员列表：成员行与账户行一条内连接读出，每条查询都带租户条件。

use super::roster::record;
use super::sorting::{after_expr, sql_order};
use super::tables::{decode_row, MembershipCol, UserCol, UserRow};
use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    decode_member_cursor, parse_id_cursor, AccountError, MemberListSort, MemberRecord,
    MemberSortColumn, DEFAULT_TENANT,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{ConnectionTrait, FromQueryResult};

#[derive(FromQueryResult)]
struct MemberJoinRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub stamp: String,
    pub disabled: bool,
    pub must_change_password: bool,
    pub challenge_failures: i64,
    pub challenge_window: i64,
    pub totp_secret: Option<String>,
    pub totp_pending: Option<String>,
    pub totp_pending_expires: i64,
    pub totp_last_step: i64,
    pub role: String,
}

impl From<MemberJoinRow> for MemberRecord {
    fn from(row: MemberJoinRow) -> Self {
        let role = row.role;
        let user = UserRow {
            id: row.id,
            username: row.username,
            display_name: row.display_name,
            password_hash: row.password_hash,
            stamp: row.stamp,
            disabled: row.disabled,
            must_change_password: row.must_change_password,
            challenge_failures: row.challenge_failures,
            challenge_window: row.challenge_window,
            totp_secret: row.totp_secret,
            totp_pending: row.totp_pending,
            totp_pending_expires: row.totp_pending_expires,
            totp_last_step: row.totp_last_step,
        };
        Self {
            account: record(user),
            role,
        }
    }
}

impl SeaOrmAccountService {
    pub async fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
            .await
    }

    /// `LIMIT` 作用在连接之后。
    pub async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let after = after.map(|id| id.to_string());
        self.list_members_in_tenant_sorted(
            tenant,
            MemberListSort::id_asc(),
            after.as_deref(),
            limit,
        )
        .await
    }

    /// 按指定索引列与方向列出租户成员：`Id` 走 `(tenant_id, user_id)`，`Role` 走 `(tenant_id, role)` + 同向 `user_id`，`Username` 联表 `users` 按同向 `(username, user_id)`。
    pub async fn list_members_in_tenant_sorted(
        &self,
        tenant: &str,
        sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let mut query = self.members_query(tenant, sort, after)?;
        self.fetch_members(query.limit(limit)).await
    }

    /// 租户成员列表的筛选与排序，不带条数：游标翻页传 `after` 边界，页码翻页由调用方另加 offset 并据此计数。
    pub(super) fn members_query(
        &self,
        tenant: &str,
        sort: MemberListSort,
        after: Option<&str>,
    ) -> Result<SelectStatement, AccountError> {
        let users = self.tables.users_iden();
        let memberships = self.tables.memberships_iden();
        let order = sql_order(sort.direction);
        let mut query = Query::select();
        for col in UserCol::ALL {
            query.column((users.clone(), col));
        }
        query
            .column((memberships.clone(), MembershipCol::Role))
            .from(memberships.clone())
            .inner_join(
                users.clone(),
                Expr::col((memberships.clone(), MembershipCol::UserId))
                    .equals((users, UserCol::Id)),
            )
            .and_where(Expr::col((memberships.clone(), MembershipCol::TenantId)).eq(tenant));
        match sort.column {
            MemberSortColumn::Id => {
                if let Some(cursor) = after.map(parse_id_cursor).transpose()? {
                    query.and_where(after_expr(
                        sort.direction,
                        Expr::col((memberships.clone(), MembershipCol::UserId)),
                        Expr::val(cursor),
                    ));
                }
                query.order_by((memberships, MembershipCol::UserId), order);
            }
            MemberSortColumn::Role => {
                if let Some((cursor_role, cursor_user_id)) =
                    after.map(decode_member_cursor).transpose()?
                {
                    let lhs = Expr::tuple([
                        Expr::col((memberships.clone(), MembershipCol::Role)),
                        Expr::col((memberships.clone(), MembershipCol::UserId)),
                    ]);
                    let rhs = Expr::tuple([Expr::val(cursor_role), Expr::val(cursor_user_id)]);
                    query.and_where(after_expr(sort.direction, lhs, rhs));
                }
                query
                    .order_by((memberships.clone(), MembershipCol::Role), order.clone())
                    .order_by((memberships, MembershipCol::UserId), order);
            }
            MemberSortColumn::Username => {
                let bytes = self.username_bytes_expr();
                if let Some((cursor_username, cursor_user_id)) =
                    after.map(decode_member_cursor).transpose()?
                {
                    let lhs = Expr::tuple([
                        bytes.clone(),
                        Expr::col((memberships.clone(), MembershipCol::UserId)),
                    ]);
                    let rhs = Expr::tuple([Expr::val(cursor_username), Expr::val(cursor_user_id)]);
                    query.and_where(after_expr(sort.direction, lhs, rhs));
                }
                query
                    .order_by_expr(bytes, order.clone())
                    .order_by((memberships, MembershipCol::UserId), order);
            }
        }
        Ok(query)
    }

    pub(super) async fn fetch_members(
        &self,
        query: &SelectStatement,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let rows: Vec<MemberJoinRow> = self
            .db
            .query_all(query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows.into_iter().map(MemberRecord::from).collect())
    }
}
