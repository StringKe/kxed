//! 轮换 TOTP 加密密钥后的批量重加密，覆盖长期未登录而未经两步验证顺带重加密的账户。

use super::tables::{decode_row, UserCol, UserRow};
use super::{now, unavailable, SeaOrmAccountService};
use crate::fly::account::{AccountError, TotpRekey};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use sea_orm::ConnectionTrait;

/// 账户表可以很大，按 id 游标分页，一次只读一页。
const PAGE_ROWS: u64 = 500;

impl SeaOrmAccountService {
    /// 把轮换前密钥加密或无版本前缀的 TOTP 密文（含未过期的待启用密文）按当前密钥重新加密，幂等。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        let mut report = TotpRekey::default();
        let mut after = None;
        loop {
            let mut query = Query::select();
            query
                .columns(UserCol::ALL)
                .from(self.tables.users_iden())
                .cond_where(
                    Cond::any()
                        .add(Expr::col(UserCol::TotpSecret).is_not_null())
                        .add(Expr::col(UserCol::TotpPending).is_not_null()),
                )
                .order_by(UserCol::Id, Order::Asc)
                .limit(PAGE_ROWS);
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
            let Some(last) = rows.last() else {
                return Ok(report);
            };
            after = Some(last.id);
            let now = now();
            for row in rows {
                let expires = row.totp_pending_expires;
                let pending = row.totp_pending.filter(|_| expires > now);
                for (column, sealed) in [
                    (UserCol::TotpSecret, row.totp_secret),
                    (UserCol::TotpPending, pending),
                ] {
                    if let Some(sealed) = sealed {
                        self.rekey_column(row.id, column, &sealed, &mut report)
                            .await?;
                    }
                }
            }
        }
    }

    async fn rekey_column(
        &self,
        id: i64,
        column: UserCol,
        sealed: &str,
        report: &mut TotpRekey,
    ) -> Result<(), AccountError> {
        let Some(fresh) = self.sealer.reseal(id, sealed) else {
            if self.sealer.open(id, sealed).is_none() {
                report.unreadable += 1;
            }
            return Ok(());
        };
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(column, fresh)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(column).eq(sealed));
        let written = self.db.execute(&update).await.map_err(unavailable)?;
        report.rekeyed += written.rows_affected();
        Ok(())
    }
}
