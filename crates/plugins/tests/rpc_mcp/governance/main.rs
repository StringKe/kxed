//! `rpc-mcp` 后台治理模式集成测试：覆盖默认平铺模式兼容、两步工具发现、风险档位、`dry_run`、幂等键与 SeaORM `#[lock_version]` 乐观锁。

mod batch_dry_run;
mod consistency;
mod discovery;
mod execution;
mod support;

use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugins::seaorm::lock_version;
use kxed_plugins::seaorm::sea_orm::{ActiveValue::Set, DatabaseConnection, EntityTrait};
use kxed_runtime::procedure::{
    AppCtxProcedures, Streamed, idempotency_key, mutation, query, subscription,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) static REFUND_EXECUTIONS: AtomicUsize = AtomicUsize::new(0);
pub(crate) static PURGE_EXECUTIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
pub(crate) struct RefundLedger {
    count: AtomicUsize,
    entries: Mutex<HashMap<String, Value>>,
}

impl RefundLedger {
    pub(crate) fn executions(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

pub(crate) mod item {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::lock_version]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "mcp_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RefundInput {
    #[garde(length(chars, min = 1, max = 32))]
    pub(crate) order_id: String,
    #[garde(range(min = 1, max = 1_000_000))]
    pub(crate) amount_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateItemInput {
    #[garde(range(min = 1))]
    pub(crate) id: i64,
    #[garde(length(chars, min = 1, max = 64))]
    pub(crate) title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PurgeInput {
    #[garde(length(chars, min = 1, max = 32))]
    pub(crate) tenant: String,
}

/// 列出公开订单摘要。
#[query(name = "mcp_gov.orders_list", public, group = "orders", risk = "low")]
async fn orders_list(_ctx: &AppCtx) -> Result<Vec<String>, AppErr> {
    Ok(vec!["ord-1".to_owned(), "ord-2".to_owned()])
}

/// 对指定订单执行退款（高危操作，支持 dry_run 演练预览）。
#[mutation(
    name = "mcp_gov.refund_order",
    role = "finance",
    group = "billing",
    risk = "high",
    dry_run
)]
async fn refund_order(ctx: &AppCtx, input: RefundInput) -> Result<Value, AppErr> {
    if input.order_id == "ord-rate-limit" {
        return Err(AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down")
            .with_code("rate_limited")
            .with_retry_after(std::time::Duration::from_secs(15)));
    }
    let idem = idempotency_key(ctx)?;
    if ctx.is_dry_run() {
        return Ok(json!({
            "preview": true,
            "order_id": input.order_id,
            "would_refund_cents": input.amount_cents,
            "idempotency_key": idem,
        }));
    }
    let ledger = ctx.require_state::<RefundLedger>()?;
    if let Some(key) = idem.as_ref()
        && let Some(cached) = ledger.entries.lock().unwrap().get(key).cloned()
    {
        return Ok(cached);
    }
    let exec_seq = ledger.count.fetch_add(1, Ordering::SeqCst) + 1;
    if !input.order_id.starts_with("cons-") {
        REFUND_EXECUTIONS.fetch_add(1, Ordering::SeqCst);
    }
    let out = json!({
        "preview": false,
        "exec_seq": exec_seq,
        "order_id": input.order_id,
        "refunded_cents": input.amount_cents,
        "idempotency_key": idem,
    });
    if let Some(key) = idem {
        ledger.entries.lock().unwrap().insert(key, out.clone());
    }
    Ok(out)
}

/// 物理清除整个租户数据（高危操作且不支持 dry_run）。
#[mutation(
    name = "mcp_gov.purge_tenant",
    role = "admin",
    group = "admin",
    risk = "high"
)]
async fn purge_tenant(_ctx: &AppCtx, input: PurgeInput) -> Result<String, AppErr> {
    PURGE_EXECUTIONS.fetch_add(1, Ordering::SeqCst);
    Ok(format!("purged {}", input.tenant))
}

/// 按乐观锁版本更新库存条目，支持 dry_run 预览与 `#[lock_version]` 校验。
#[mutation(
    name = "mcp_gov.update_item",
    public,
    group = "inventory",
    risk = "medium",
    dry_run
)]
async fn update_item(ctx: &AppCtx, input: UpdateItemInput) -> Result<Value, AppErr> {
    let db = ctx.require_state::<DatabaseConnection>()?;
    let existing = item::Entity::find_by_id(input.id)
        .one(&*db)
        .await
        .map_err(AppErr::internal)?
        .ok_or_else(AppErr::not_found)?;
    let expected = ctx.expected_version().ok_or_else(|| {
        AppErr::new(
            StatusCode::PRECONDITION_REQUIRED,
            "expected_version is required",
        )
        .with_code("rpc_required")
    })?;
    if ctx.is_dry_run() {
        return Ok(json!({
            "preview": true,
            "id": existing.id,
            "current_version": existing.lock_version,
            "expected_version": expected,
            "would_conflict": existing.lock_version != expected,
            "next_title": input.title,
        }));
    }
    let active = item::ActiveModel {
        id: Set(existing.id),
        title: Set(input.title),
        lock_version: Set(expected),
    };
    let saved = lock_version::update_checked(&*db, active).await?;
    Ok(json!({
        "preview": false,
        "id": saved.id,
        "title": saved.title,
        "lock_version": saved.lock_version,
    }))
}

#[mutation(name = "mcp_gov.internal_sweep", internal)]
async fn internal_sweep(_ctx: &AppCtx) -> Result<bool, AppErr> {
    Ok(true)
}

#[subscription(name = "mcp_gov.stream", public)]
async fn live_stream(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(1_u64)])))
}
