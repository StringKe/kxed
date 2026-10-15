//! 管理面的账户查询、停用与删除。认证不做邮件，运维靠这里按用户名找到账户 id，并停用或删除不再使用的账户。

use super::limits::{account_bucket, reauth_bucket};
use super::tables::{login_limit, membership, recovery_code, user};
use super::username::normalized;
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::account::{AccountError, AccountRecord};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait};

fn record(row: user::Model) -> AccountRecord {
    AccountRecord {
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        disabled: row.disabled,
        totp_enabled: row.totp_secret.is_some(),
    }
}

impl SeaOrmAccountService {
    /// 与 [`Self::find_user`] 同样按规整后的用户名查找。
    pub async fn show_user(&self, username: &str) -> Result<Option<AccountRecord>, AccountError> {
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(normalized(username)))
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(found.map(record))
    }

    /// 按 id 升序、从 `after` 之后取至多 `limit` 个：账户表可以很大，一次只读一页。
    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let mut query = user::Entity::find().order_by_asc(user::Column::Id);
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

    /// 停用与换安全戳同一条 UPDATE：登录被拒的同时，已有 session 与进行到一半的第二因素挑战在下一次校验时失效。
    /// 启用不换戳，停用前的 session 不会复活。账户不存在返回 `Denied`。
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

    /// 账户行、成员关系、恢复码与这个账户的失败计数在一个事务里删除，用户名随即可以重新开户。账户不存在返回 `Denied`。
    /// 认证记录不在这几张表里：账户行没了，validator 在下一次校验时让它们失效，`fly user delete` 另外按 `RevokeScope::All` 立即撤销。
    pub async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        let txn = self.db.begin().await.map_err(unavailable)?;
        let deleted = user::Entity::delete_by_id(user)
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        if deleted.rows_affected != 1 {
            return Err(AccountError::Denied);
        }
        membership::Entity::delete_many()
            .filter(membership::Column::UserId.eq(user))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        recovery_code::Entity::delete_many()
            .filter(recovery_code::Column::UserId.eq(user))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        login_limit::Entity::delete_many()
            .filter(login_limit::Column::Bucket.is_in([account_bucket(user), reauth_bucket(user)]))
            .exec(&txn)
            .await
            .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)
    }
}
