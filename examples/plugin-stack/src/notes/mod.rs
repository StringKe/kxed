pub mod entity;
mod touch;

use crate::logged;
use kxed::axum::http::{HeaderMap, HeaderName, StatusCode};
use kxed::axum::response::{IntoResponse, Response};
use kxed::plugin::{Plugin, PluginDependencies, PluginError, PluginFuture, PluginStart};
use kxed::prelude::*;
use kxed::task_storage::TaskStoreError;
use kxed::{IdempotencyKey, ResultReadError, TaskId, TaskSpec, TaskSubmitError};
use kxed_plugin_seaorm::audit::DateTimeUtc;
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, DbErr,
    TransactionTrait,
};
use kxed_plugin_seaorm::{SeaOrmPlugin, SqlDialect};
use std::sync::Arc;
use touch::TouchNote;

/// 与 auth、task schema 不同的 advisory lock 键，两个 i32 取自 ASCII `note` 与 `kxed`。
const SCHEMA_LOCK: &str = "SELECT pg_advisory_xact_lock(1852798053, 1803052388)";
const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
struct CommitUnknownResponse {
    error: &'static str,
    task_id: String,
}

/// 提交确认丢失时 Task 可能已经接纳：回 504 并带上 TaskId，不给可重试的 503，
/// 客户端用原 `Idempotency-Key` 重提时存储返回原 Task，不会产生第二个。
pub(crate) enum TouchErr {
    App(AppErr),
    CommitUnknown(TaskId),
}

impl From<AppErr> for TouchErr {
    fn from(error: AppErr) -> Self {
        Self::App(error)
    }
}

impl IntoResponse for TouchErr {
    fn into_response(self) -> Response {
        match self {
            Self::App(error) => error.into_response(),
            Self::CommitUnknown(id) => (
                StatusCode::GATEWAY_TIMEOUT,
                Json(CommitUnknownResponse {
                    error: "commit_unknown",
                    task_id: id.to_string(),
                }),
            )
                .into_response(),
        }
    }
}

/// 建表放在 plugin start：失败即启动失败，进程不会带着缺表的数据库对外服务。
pub(crate) struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<SeaOrmPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let db = ctx.state::<DatabaseConnection>()?;
            ensure_table(&db).await.map_err(|error| {
                tracing::error!(error = %error, "notes table creation failed");
                PluginError::message("notes table creation failed")
            })
        })
    }
}

/// PostgreSQL 的 `CREATE TABLE IF NOT EXISTS` 在并发会话间不是原子的，多副本同时首启时
/// 后到者会撞上 catalog 唯一约束，因此先在事务里取 advisory lock 串行化。
pub async fn ensure_table(db: &DatabaseConnection) -> Result<(), DbErr> {
    let dialect = kxed_plugin_seaorm::dialect(db).await?;
    if dialect != SqlDialect::Postgres {
        return db.execute(&entity::create_table(dialect)).await.map(drop);
    }
    let transaction = db.begin().await?;
    transaction.execute_unprepared(SCHEMA_LOCK).await?;
    transaction.execute(&entity::create_table(dialect)).await?;
    transaction.commit().await
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct NoteInput {
    title: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct NoteView {
    id: i64,
    title: String,
    created_at: DateTimeUtc,
    created_by_type: String,
    created_by_id: i64,
    updated_at: DateTimeUtc,
    updated_by_type: String,
    updated_by_id: i64,
}

impl From<entity::Model> for NoteView {
    fn from(note: entity::Model) -> Self {
        Self {
            id: note.id,
            title: note.title,
            created_at: note.created_at,
            created_by_type: note.created_by_type,
            created_by_id: note.created_by_id,
            updated_at: note.updated_at,
            updated_by_type: note.updated_by_type,
            updated_by_id: note.updated_by_id,
        }
    }
}

/// 请求体不携带审计列：`before_save` 按请求作用域里的登录身份写 created_* 与 updated_*。
pub(crate) async fn create_note(
    ctx: AppCtx,
    Json(input): Json<NoteInput>,
) -> Result<(StatusCode, Json<NoteView>), AppErr> {
    let limit = entity::MAX_TITLE_BYTES as usize;
    if input.title.trim().is_empty() || input.title.len() > limit {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("title must contain between 1 and {limit} bytes"),
        ));
    }
    let db = database(&ctx)?;
    let note = entity::ActiveModel {
        title: Set(input.title),
        ..Default::default()
    }
    .insert(&*db)
    .await
    .map_err(|error| {
        logged(
            StatusCode::INTERNAL_SERVER_ERROR,
            "note creation failed",
            error,
        )
    })?;
    Ok((StatusCode::CREATED, Json(note.into())))
}

pub(crate) async fn show_note(Path(id): Path<i64>, ctx: AppCtx) -> Result<Json<NoteView>, AppErr> {
    let db = database(&ctx)?;
    Ok(Json(visible(&db, id).await?.into()))
}

/// 等 Task 到达终态再读库返回，响应里的 updated_* 就是 Task handler 写下的值。
pub(crate) async fn touch_note(
    Path(id): Path<i64>,
    headers: HeaderMap,
    ctx: AppCtx,
) -> Result<Json<NoteView>, TouchErr> {
    let db = database(&ctx)?;
    visible(&db, id).await?;
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::message("task service unavailable"))?;
    let mut options = TaskOptions::new(TouchNote::MAX_ENCODED_RESULT_BYTES).map_err(|error| {
        logged(
            StatusCode::INTERNAL_SERVER_ERROR,
            "touch task options rejected",
            error,
        )
    })?;
    if let Some(value) = headers.get(IDEMPOTENCY_KEY) {
        let key = value
            .to_str()
            .ok()
            .and_then(|value| IdempotencyKey::new(value).ok())
            .ok_or_else(|| {
                AppErr::new(
                    StatusCode::BAD_REQUEST,
                    "idempotency-key must be 1..=256 bytes of visible ASCII",
                )
            })?;
        options = options.with_idempotency_key(key);
    }
    let handle = TouchNote { id }
        .submit(&service, options)
        .await
        .map_err(submit_error)?;
    let outcome = handle.result().await.map_err(|error| {
        logged(
            result_status(&error),
            "touch task result unavailable",
            error,
        )
    })?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(()) => Ok(Json(visible(&db, id).await?.into())),
        // Task 与请求之间 note 可能已被删除，此时回到查询给出的 404。
        other => {
            visible(&db, id).await?;
            Err(logged(
                StatusCode::INTERNAL_SERVER_ERROR,
                "note touch failed",
                format!("{other:?}"),
            )
            .into())
        }
    }
}

async fn visible(db: &DatabaseConnection, id: i64) -> Result<entity::Model, AppErr> {
    entity::visible(db, id)
        .await
        .map_err(|error| {
            logged(
                StatusCode::INTERNAL_SERVER_ERROR,
                "note lookup failed",
                error,
            )
        })?
        .ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "note not found"))
}

fn database(ctx: &AppCtx) -> Result<Arc<DatabaseConnection>, AppErr> {
    ctx.state::<DatabaseConnection>()
        .ok_or_else(|| AppErr::message("database connection unavailable"))
}

fn submit_error(error: TaskSubmitError) -> TouchErr {
    if let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error {
        tracing::error!(task_id = %id, "touch task commit outcome is unknown");
        return TouchErr::CommitUnknown(id);
    }
    logged(submit_status(&error), "touch task was not accepted", error).into()
}

fn submit_status(error: &TaskSubmitError) -> StatusCode {
    match error {
        TaskSubmitError::Closed
        | TaskSubmitError::AdmissionTimeout
        | TaskSubmitError::NoExecutor => StatusCode::SERVICE_UNAVAILABLE,
        TaskSubmitError::IdempotencyConflict => StatusCode::CONFLICT,
        TaskSubmitError::Storage(error) => storage_status(error),
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn result_status(error: &ResultReadError) -> StatusCode {
    match error {
        ResultReadError::OwnerUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        ResultReadError::Storage(error) => storage_status(error),
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn storage_status(error: &TaskStoreError) -> StatusCode {
    match error {
        TaskStoreError::Unavailable | TaskStoreError::Overloaded => StatusCode::SERVICE_UNAVAILABLE,
        TaskStoreError::CommitUnknown(_) => StatusCode::GATEWAY_TIMEOUT,
        TaskStoreError::IdempotencyConflict => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
