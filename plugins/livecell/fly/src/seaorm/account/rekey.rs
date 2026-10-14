//! 轮换 TOTP 加密密钥后的批量重加密。只靠第二因素通过时顺带写回的话，长期不登录的账户在旧 key 删掉后就解不开了。

use super::tables::user;
use super::{now, unavailable, SeaOrmAccountService};
use crate::account::{AccountError, TotpRekey};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

/// 账户表可以很大，按 id 游标分页，一次只读一页。
const PAGE_ROWS: u64 = 500;

impl SeaOrmAccountService {
    /// 把只有旧密钥解得开的 TOTP 密钥（含未过期的待启用密钥）按当前密钥重新加密，幂等。只在库里仍是读到的那份密文时写回，
    /// 并发的重新绑定、清除或登录时的写回不被覆盖；哪把密钥都解不开的计入 `unreadable`，行不动。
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
        let Some(fresh) = self.totp_key.reseal(id, sealed) else {
            if self.totp_key.open(id, sealed).is_none() {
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
        report.resealed += written.rows_affected;
        Ok(())
    }
}
