//! 订单的全部 SQL。每条查询、计数与写入都带 `tenant_id`，改与删另带「创建者本人或本租户 admin」条件，
//! 先查权限再写的中间窗口里成员关系被撤销，写入也不会越权落地。

use crate::db::{self, Db};
use kxed::plugins::auth::sea_orm::{DbErr, QueryResult};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::Viewer;
use serde_json::{json, Value};

/// 本次请求的可信身份：用户与租户来自认证 session，角色每次从成员表重新读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub user: i64,
    pub tenant: String,
    pub admin: bool,
}

pub fn failed(error: DbErr) -> ResourceError {
    tracing::warn!(%error, "orders query failed");
    ResourceError::failed("Orders are temporarily unavailable")
}

pub async fn scope(
    accounts: &SeaOrmAccountService,
    viewer: &Viewer,
) -> Result<Option<Scope>, ResourceError> {
    let (Some(user), Some(tenant)) = (
        viewer
            .subject()
            .and_then(|subject| subject.parse::<i64>().ok()),
        viewer.tenant(),
    ) else {
        return Ok(None);
    };
    let role = accounts
        .role(user, tenant)
        .await
        .map_err(|_| ResourceError::failed("Orders are temporarily unavailable"))?;
    Ok(role.map(|role| Scope {
        user,
        tenant: tenant.to_owned(),
        admin: role == "admin",
    }))
}

const COLUMNS: &str = "o.id, o.reference, o.title, o.amount, o.created_by, u.display_name AS owner FROM fly_orders o JOIN fly_users u ON u.id = o.created_by";

fn record(row: &QueryResult) -> Result<Value, DbErr> {
    Ok(json!({
        "id": row.try_get::<i64>("", "id")?,
        "reference": row.try_get::<String>("", "reference")?,
        "title": row.try_get::<String>("", "title")?,
        "amount": row.try_get::<i64>("", "amount")?,
        "created_by": row.try_get::<i64>("", "created_by")?,
        "owner": row.try_get::<String>("", "owner")?,
    }))
}

pub async fn page(
    db: &Db,
    scope: &Scope,
    offset: u64,
    limit: u32,
) -> Result<(Vec<Value>, u64), DbErr> {
    let rows = db::all(
        db,
        &format!("SELECT {COLUMNS} WHERE o.tenant_id = ? ORDER BY o.id LIMIT ? OFFSET ?"),
        vec![
            scope.tenant.clone().into(),
            i64::from(limit).into(),
            (offset as i64).into(),
        ],
    )
    .await?;
    let records = rows.iter().map(record).collect::<Result<Vec<_>, _>>()?;
    let total: i64 = db::one(
        db,
        "SELECT COUNT(*) AS total FROM fly_orders WHERE tenant_id = ?",
        vec![scope.tenant.clone().into()],
    )
    .await?
    .map(|row| row.try_get("", "total"))
    .transpose()?
    .unwrap_or(0);
    Ok((records, total.max(0) as u64))
}

pub async fn find(db: &Db, scope: &Scope, id: i64) -> Result<Option<Value>, DbErr> {
    let row = db::one(
        db,
        &format!("SELECT {COLUMNS} WHERE o.id = ? AND o.tenant_id = ?"),
        vec![id.into(), scope.tenant.clone().into()],
    )
    .await?;
    row.as_ref().map(record).transpose()
}

pub struct Draft {
    pub reference: String,
    pub title: String,
    pub amount: i64,
}

/// `reference` 是业务幂等键：同一个人用同样内容重提一次（重挂后重放、超时重试）拿回原来的 id，不写第二行。
pub async fn create(
    db: &Db,
    scope: &Scope,
    draft: &Draft,
) -> Result<Result<i64, ResourceError>, DbErr> {
    let inserted = db::one(
        db,
        "INSERT INTO fly_orders (tenant_id, reference, title, amount, created_by) VALUES (?, ?, ?, ?, ?) ON CONFLICT (tenant_id, reference) DO NOTHING RETURNING id",
        vec![scope.tenant.clone().into(), draft.reference.clone().into(), draft.title.clone().into(), draft.amount.into(), scope.user.into()],
    )
    .await?;
    if let Some(row) = inserted {
        return Ok(Ok(row.try_get("", "id")?));
    }
    let existing = db::one(db, "SELECT id, title, amount, created_by FROM fly_orders WHERE tenant_id = ? AND reference = ?", vec![scope.tenant.clone().into(), draft.reference.clone().into()]).await?;
    let Some(existing) = existing else {
        return Ok(Err(ResourceError::conflict(
            "Order reference changed concurrently; retry",
        )));
    };
    let same = existing.try_get::<i64>("", "created_by")? == scope.user
        && existing.try_get::<String>("", "title")? == draft.title
        && existing.try_get::<i64>("", "amount")? == draft.amount;
    if same {
        Ok(Ok(existing.try_get("", "id")?))
    } else {
        Ok(Err(ResourceError::conflict(
            "Order reference is already used",
        )))
    }
}

const ROW_RULE: &str = "id = ? AND tenant_id = ? AND (created_by = ? OR EXISTS (SELECT 1 FROM fly_memberships m WHERE m.user_id = ? AND m.tenant_id = fly_orders.tenant_id AND m.role = 'admin'))";

pub async fn update(
    db: &Db,
    scope: &Scope,
    id: i64,
    title: &str,
    amount: i64,
) -> Result<u64, DbErr> {
    db::execute(
        db,
        &format!("UPDATE fly_orders SET title = ?, amount = ? WHERE {ROW_RULE}"),
        vec![
            title.into(),
            amount.into(),
            id.into(),
            scope.tenant.clone().into(),
            scope.user.into(),
            scope.user.into(),
        ],
    )
    .await
}

pub async fn delete(db: &Db, scope: &Scope, id: i64) -> Result<u64, DbErr> {
    db::execute(
        db,
        &format!("DELETE FROM fly_orders WHERE {ROW_RULE}"),
        vec![
            id.into(),
            scope.tenant.clone().into(),
            scope.user.into(),
            scope.user.into(),
        ],
    )
    .await
}

/// 行存在于本租户时返回创建者；别的租户的行与不存在的行同样返回 `None`，不泄露存在性。
pub async fn creator(db: &Db, scope: &Scope, id: i64) -> Result<Option<i64>, DbErr> {
    let row = db::one(
        db,
        "SELECT created_by FROM fly_orders WHERE id = ? AND tenant_id = ?",
        vec![id.into(), scope.tenant.clone().into()],
    )
    .await?;
    row.map(|row| row.try_get("", "created_by")).transpose()
}
