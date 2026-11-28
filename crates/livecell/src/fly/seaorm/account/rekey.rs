//! 轮换 TOTP 加密密钥后的批量重加密，覆盖长期未登录而未经两步验证顺带重加密的账户。

use super::tables::user;
use super::{now, unavailable, SeaOrmAccountService};
use crate::fly::account::{AccountError, TotpRekey};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

/// 账户表可以很大，按 id 游标分页，一次只读一页。
const PAGE_ROWS: u64 = 500;

impl SeaOrmAccountService {
    /// 把轮换前密钥加密或无版本前缀的 TOTP 密文（含未过期的待启用密文）按当前密钥重新加密，幂等。
    /// 仅在库内仍为所读密文时写回，不覆盖并发重绑、清除或登录写回；无法用任何已配置密钥解密的行计入 `unreadable` 并保持原值。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        let mut report = TotpRekey::default();
        let mut after = None;
        loop {
            let mut query = user::Entity::find()
                .filter(
                    Condition::any()
                        .add(user::Column::TotpSecret.is_not_null())
                        .add(user::Column::TotpPending.is_not_null()),
                )
                .order_by_asc(user::Column::Id)
                .limit(PAGE_ROWS);
            if let Some(after) = after {
                query = query.filter(user::Column::Id.gt(after));
            }
            let rows = query.all(&self.db).await.map_err(unavailable)?;
            let Some(last) = rows.last() else {
                return Ok(report);
            };
            after = Some(last.id);
            let now = now();
            for row in rows {
                let expires = row.totp_pending_expires;
                let pending = row.totp_pending.filter(|_| expires > now);
                for (column, sealed) in [
                    (user::Column::TotpSecret, row.totp_secret),
                    (user::Column::TotpPending, pending),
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
        column: user::Column,
        sealed: &str,
        report: &mut TotpRekey,
    ) -> Result<(), AccountError> {
        let Some(fresh) = self.sealer.reseal(id, sealed) else {
            if self.sealer.open(id, sealed).is_none() {
                report.unreadable += 1;
            }
            return Ok(());
        };
        let written = user::Entity::update_many()
            .col_expr(column, Expr::val(fresh))
            .filter(user::Column::Id.eq(id))
            .filter(column.eq(sealed))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        report.rekeyed += written.rows_affected;
        Ok(())
    }
}
