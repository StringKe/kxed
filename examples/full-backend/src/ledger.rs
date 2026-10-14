//! 业务账本：两个 durable 订阅者按投递键、每秒 Cron tick 按 TaskId 各写一行，重复执行只留第一行。
//! `cargo xtask db-outage` 读它判定数据源中断后每个订阅者至少投递一次、业务写入只有一行、每个 occurrence 只有一个 Task。

use super::AuditEvent;
use kxed::plugins::openapi::utoipa;
use kxed::plugins::seaorm::sea_orm::sea_query::{
    ColumnDef, Expr, ExprTrait, InsertStatement, Query, Table, TableCreateStatement,
};
use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, SqlErr};
use kxed::prelude::*;
use kxed::task::TaskOrigin;

const DELIVERIES: &str = "full_backend_audit_deliveries";
const CRON_RUNS: &str = "full_backend_cron_runs";
const LEDGER: &str = "ledger";
const ARCHIVE: &str = "archive";

#[on(AuditEvent, durable)]
async fn ledger_audit(ctx: &TaskCtx, event: AuditEvent) -> Result<(), AppErr> {
    record_delivery(ctx, LEDGER, event.action).await
}

#[on(AuditEvent, durable)]
async fn archive_audit(ctx: &TaskCtx, event: AuditEvent) -> Result<(), AppErr> {
    record_delivery(ctx, ARCHIVE, event.action).await
}

async fn record_delivery(ctx: &TaskCtx, subscriber: &str, action: String) -> Result<(), AppErr> {
    let db = ctx.db()?;
    ensure_tables(&db).await?;
    let id = format!("{subscriber}:{}", ctx.delivery_key().as_str());
    let insert = Query::insert()
        .into_table(DELIVERIES)
        .columns(["id", "subscriber", "action"])
        .values_panic([Expr::val(id), Expr::val(subscriber), Expr::val(action)])
        .to_owned();
    insert_once(&db, &insert).await?;
    Ok(())
}

/// 同一 occurrence 的 Task 被重新领取时 TaskId 不变，只留第一行；同一 occurrence 出现第二个 TaskId 才是重复接纳。
pub(super) async fn record_cron_run(ctx: &TaskCtx) -> Result<(), AppErr> {
    let TaskOrigin::Cron(occurrence) = ctx.origin() else {
        return Ok(());
    };
    let db = ctx.db()?;
    ensure_tables(&db).await?;
    let insert = Query::insert()
        .into_table(CRON_RUNS)
        .columns(["task_id", "schedule_id", "occurrence"])
        .values_panic([
            Expr::val(ctx.id().to_string()),
            Expr::val(occurrence.schedule_id().to_string()),
            Expr::val(occurrence.to_string()),
        ])
        .to_owned();
    insert_once(&db, &insert).await?;
    Ok(())
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct AuditDeliveries {
    ledger: u64,
    archive: u64,
}

#[utoipa::path(
    get, path = "/audit/{action}", tag = "events",
    params(("action" = String, Path, description = "Action text of the emitted audit event")),
    responses((status = 200, body = AuditDeliveries), (status = 503, description = "The business database is temporarily unavailable")),
)]
pub(super) async fn audit_deliveries(
    Path(action): Path<String>,
    ctx: AppCtx,
) -> Result<Json<AuditDeliveries>, AppErr> {
    let db = ctx.db()?;
    ensure_tables(&db).await?;
    let select = Query::select()
        .column("subscriber")
        .from(DELIVERIES)
        .and_where(Expr::col("action").eq(action))
        .to_owned();
    let mut counts = AuditDeliveries {
        ledger: 0,
        archive: 0,
    };
    for row in db.query_all(&select).await? {
        let subscriber: String = row.try_get("", "subscriber")?;
        match subscriber.as_str() {
            LEDGER => counts.ledger += 1,
            ARCHIVE => counts.archive += 1,
            other => return Err(AppErr::internal(format!("unknown subscriber {other}"))),
        }
    }
    Ok(Json(counts))
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct CronRun {
    occurrence: String,
    task_id: String,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct CronRuns {
    runs: Vec<CronRun>,
}

#[utoipa::path(
    get, path = "/cron/{id}/runs", tag = "cron",
    params(("id" = String, Path, description = "Schedule id returned by POST /cron/tick")),
    responses((status = 200, body = CronRuns), (status = 503, description = "The business database is temporarily unavailable")),
)]
pub(super) async fn cron_runs(
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CronRuns>, AppErr> {
    let db = ctx.db()?;
    ensure_tables(&db).await?;
    let select = Query::select()
        .columns(["occurrence", "task_id"])
        .from(CRON_RUNS)
        .and_where(Expr::col("schedule_id").eq(id))
        .to_owned();
    let mut runs = Vec::new();
    for row in db.query_all(&select).await? {
        runs.push(CronRun {
            occurrence: row.try_get("", "occurrence")?,
            task_id: row.try_get("", "task_id")?,
        });
    }
    Ok(Json(CronRuns { runs }))
}

fn tables() -> [(&'static str, TableCreateStatement); 2] {
    let deliveries = Table::create()
        .table(DELIVERIES)
        .if_not_exists()
        .col(
            ColumnDef::new("id")
                .string_len(300)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new("subscriber").string_len(32).not_null())
        .col(ColumnDef::new("action").text().not_null())
        .to_owned();
    let cron_runs = Table::create()
        .table(CRON_RUNS)
        .if_not_exists()
        .col(
            ColumnDef::new("task_id")
                .string_len(64)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new("schedule_id").string_len(128).not_null())
        .col(ColumnDef::new("occurrence").string_len(255).not_null())
        .to_owned();
    [(DELIVERIES, deliveries), (CRON_RUNS, cron_runs)]
}

/// 示例没开 `seaorm-migration`，账本表读不到时才建；不按进程缓存，测试里每个 App 各有一份内存库。
/// 多个进程同时建表时 PostgreSQL 可能报系统目录唯一冲突，这时表已由另一个进程建好，能读到表就放行。
async fn ensure_tables(db: &DatabaseConnection) -> Result<(), DbErr> {
    for (table, create) in tables() {
        let probe = Query::select()
            .expr(Expr::val(1_i32))
            .from(table)
            .limit(1)
            .to_owned();
        if db.query_all(&probe).await.is_ok() {
            continue;
        }
        if let Err(error) = db.execute(&create).await {
            if db.query_all(&probe).await.is_err() {
                return Err(error);
            }
        }
    }
    Ok(())
}

async fn insert_once(db: &DatabaseConnection, insert: &InsertStatement) -> Result<(), DbErr> {
    match db.execute(insert).await {
        Ok(_) => Ok(()),
        Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}
