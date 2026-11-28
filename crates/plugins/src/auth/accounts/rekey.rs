//! 轮换 `app.key` 后的 TOTP 密钥批量重加密：确保长期未登录账户的密文在下线 `app.previous_keys` 前全部迁移至当前密钥。

use super::entity::users;
use super::{unavailable, SeaOrmAccounts};
use crate::auth::AuthError;
use kxed_core::AppErr;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

/// 账户表按 ID 游标分页读取的单页大小。
const PAGE_ROWS: u64 = 500;

/// [`SeaOrmAccounts::rekey_totp`] 的执行统计：`unreadable` 为 0 时，表中无依赖 `app.previous_keys` 解密的密文（字段布局与 `kxed::plugins::fly::account::TotpRekey` 一致）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TotpRekey {
    /// 本次按当前 `app.key` 重新加密写回的行数。
    pub rekeyed: u64,
    /// 全部已配置密钥均无法解密的行数（需通过 `auth totp reset` 重置）。
    pub unreadable: u64,
}

impl SeaOrmAccounts {
    /// 幂等地将仅能由 `app.previous_keys` 解开的 TOTP 密钥按当前 `app.key` 重新加密：仅当列值仍等于读取时的密文才条件写回，不覆盖并发变更；无法解密的行计入 `unreadable` 且保持原状。
    pub async fn rekey_totp(&self) -> Result<TotpRekey, AppErr> {
        let mut report = TotpRekey::default();
        let mut after = None;
        loop {
            let mut query = users::Entity::find()
                .filter(users::Column::TotpSecret.is_not_null())
                .order_by_asc(users::Column::Id)
                .limit(PAGE_ROWS);
            if let Some(after) = after {
                query = query.filter(users::Column::Id.gt(after));
            }
            let page = query.all(self.db());
            let rows = self
                .bounded(async { page.await.map_err(unavailable) })
                .await?;
            let Some(last) = rows.last() else {
                return Ok(report);
            };
            after = Some(last.id);
            for row in rows {
                let Some(sealed) = row.totp_secret else {
                    continue;
                };
                if !self.readable(row.id, &sealed) {
                    report.unreadable += 1;
                    continue;
                }
                report.rekeyed += self.reseal_row(row.id, &sealed).await?;
            }
        }
    }

    /// 将先前密钥加密的密文按当前 `app.key` 重新加密，并以列值仍为 `sealed` 为条件写回，返回受影响行数。
    pub(crate) async fn reseal_row(&self, id: i64, sealed: &str) -> Result<u64, AuthError> {
        let Some(fresh) = self.reseal(id, sealed)? else {
            return Ok(0);
        };
        let write = users::Entity::update_many()
            .col_expr(users::Column::TotpSecret, Expr::val(fresh))
            .filter(users::Column::Id.eq(id))
            .filter(users::Column::TotpSecret.eq(sealed))
            .exec(self.db());
        let written = self
            .bounded(async { write.await.map_err(unavailable) })
            .await?;
        Ok(written.rows_affected)
    }
}
