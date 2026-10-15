//! 轮换 `app.key` 后的 TOTP 密钥重加密。只靠第二因素通过时顺带写回的话，长期不登录的账户在旧 key 删掉后就解不开了。

use super::entity::users;
use super::{unavailable, SeaOrmAccounts};
use crate::AuthError;
use kxed_core::AppErr;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

/// 账户表可以很大，按 id 游标分页，一次只读一页。
const PAGE_ROWS: u64 = 500;

/// [`SeaOrmAccounts::rekey_totp`] 的结果：`unreadable` 为 0 时，库里已没有只靠旧 key 才解得开的密文。
/// Fly 的 `AccountAdmin::rekey_totp` 返回同名同字段的另一个类型 `kxed::plugins::fly::account::TotpRekey`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TotpRekey {
    /// 这次按当前 key 重新加密写回的行数。
    pub resealed: u64,
    /// 哪把已配置的 key 都解不开的行数，这些账户只能 `auth totp reset`。
    pub unreadable: u64,
}

impl SeaOrmAccounts {
    /// 把只有 `app.previous_keys` 解得开的 TOTP 密钥按当前 `app.key` 重新加密，幂等。只在库里仍是读到的那份密文时写回，
    /// 并发的启用、清除或登录时的写回不被覆盖；解不开的计入 `unreadable`，行不动。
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
                report.resealed += self.reseal_row(row.id, &sealed).await?;
            }
        }
    }

    /// 旧 key 加密的密文换成当前 key 加密，以库里仍是 `sealed` 为条件写回；返回写回的行数。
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
