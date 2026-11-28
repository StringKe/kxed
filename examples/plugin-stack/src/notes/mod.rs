mod edit;
pub mod entity;
mod export;
mod migration;
mod touch;

use kxed::http::extract::IdempotencyKeyHeader;
use kxed::prelude::*;
use kxed_plugins::seaorm::audit::DateTimeUtc;
use kxed_plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use kxed_plugins::seaorm::AppCtxDatabase;
pub use migration::migrate;
pub(crate) use migration::{migration_lock, Migrator};
pub(crate) use touch::TouchNote;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct NoteInput {
    title: String,
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct NoteId {
    id: i64,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct NoteView {
    id: i64,
    title: String,
    lock_version: i64,
    #[schema(value_type = String)]
    created_at: DateTimeUtc,
    created_by_type: String,
    created_by_id: i64,
    #[schema(value_type = String)]
    updated_at: DateTimeUtc,
    updated_by_type: String,
    updated_by_id: i64,
}

impl From<entity::Model> for NoteView {
    fn from(note: entity::Model) -> Self {
        Self {
            id: note.id,
            title: note.title,
            lock_version: note.lock_version,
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
#[mutation(name = "notes.create", post = "/private/notes", status = 201)]
pub(crate) async fn create_note(ctx: &AppCtx, input: NoteInput) -> Result<NoteView, AppErr> {
    let db = ctx.db()?;
    let note = draft(input.title)?.insert(&*db).await?;
    Ok(note.into())
}

pub(super) fn draft(title: String) -> Result<entity::ActiveModel, AppErr> {
    let limit = entity::MAX_TITLE_BYTES as usize;
    if title.trim().is_empty() || title.len() > limit {
        return Err(AppErr::bad_request(format!(
            "title must contain between 1 and {limit} bytes"
        )));
    }
    Ok(entity::ActiveModel {
        title: Set(title),
        ..Default::default()
    })
}

#[query(name = "notes.show", get = "/private/notes/{id}")]
pub(crate) async fn show_note(ctx: &AppCtx, input: NoteId) -> Result<NoteView, AppErr> {
    let db = ctx.db()?;
    Ok(visible(&db, input.id).await?.into())
}

/// 等 Task 到达终态再读库返回，响应里的 updated_* 就是 Task handler 写下的值。
/// 提交确认丢失时框架回带 `task_id` 的 504 `task_commit_unknown`，客户端用原 `Idempotency-Key` 重提取回原 Task。
pub(crate) async fn touch_note(
    Path(id): Path<i64>,
    key: Option<IdempotencyKeyHeader>,
    ctx: AppCtx,
) -> Result<Json<NoteView>, AppErr> {
    let db = ctx.db()?;
    visible(&db, id).await?;
    match ctx
        .submit(TouchNote { id })
        .maybe_key(key)
        .await?
        .output()
        .await
    {
        Ok(()) => Ok(Json(visible(&db, id).await?.into())),
        // Task 与请求之间 note 可能已被删除，此时回到查询给出的 404。
        Err(error) => {
            visible(&db, id).await?;
            Err(error.into())
        }
    }
}

pub(super) async fn visible(db: &DatabaseConnection, id: i64) -> Result<entity::Model, AppErr> {
    entity::visible(db, id).await?.ok_or_else(AppErr::not_found)
}
