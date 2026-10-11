//! 管理面的账户查询与停用。认证不做邮件，运维靠这里按用户名找到账户 id，并停用不再使用的账户。

use super::tables::user;
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::account::{AccountError, AccountRecord};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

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
    pub async fn show_user(&self, username: &str) -> Result<Option<AccountRecord>, AccountError> {
        let found = user::Entity::find()
            .filter(user::Column::Username.eq(username))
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
}
