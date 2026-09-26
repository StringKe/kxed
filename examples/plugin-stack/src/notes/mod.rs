pub mod entity;
mod touch;

use kxed::axum::http::StatusCode;
use kxed::plugin::{Plugin, PluginDependencies, PluginError, PluginFuture, PluginStart};
use kxed::prelude::*;
use kxed::TaskSpec;
use kxed_plugin_seaorm::audit::DateTimeUtc;
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection,
};
use kxed_plugin_seaorm::SeaOrmPlugin;
use std::sync::Arc;
use touch::TouchNote;

/// 建表放在 plugin start：失败即启动失败，进程不会带着缺表的数据库对外服务。
pub(crate) struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<SeaOrmPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let db = ctx.state::<DatabaseConnection>()?;
            db.execute(&entity::create_table(db.get_database_backend()))
                .await
                .map_err(|_| PluginError::message("notes table creation failed"))?;
            Ok(())
        })
    }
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
    .map_err(|_| AppErr::message("note creation failed"))?;
    Ok((StatusCode::CREATED, Json(note.into())))
}

pub(crate) async fn show_note(Path(id): Path<i64>, ctx: AppCtx) -> Result<Json<NoteView>, AppErr> {
    let db = database(&ctx)?;
    Ok(Json(visible(&db, id).await?.into()))
}

/// 等 Task 到达终态再读库返回，响应里的 updated_* 就是 Task handler 写下的值。
pub(crate) async fn touch_note(Path(id): Path<i64>, ctx: AppCtx) -> Result<Json<NoteView>, AppErr> {
    let db = database(&ctx)?;
    visible(&db, id).await?;
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::message("task service unavailable"))?;
    let options = TaskOptions::new(TouchNote::MAX_ENCODED_RESULT_BYTES)
        .map_err(|_| AppErr::message("touch task options rejected"))?;
    let handle = TouchNote { id }
        .submit(&service, options)
        .await
        .map_err(|_| unavailable("touch task was not accepted"))?;
    let outcome = handle
        .result()
        .await
        .map_err(|_| unavailable("touch task result unavailable"))?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(()) => Ok(Json(visible(&db, id).await?.into())),
        _ => Err(AppErr::message("note touch failed")),
    }
}

async fn visible(db: &DatabaseConnection, id: i64) -> Result<entity::Model, AppErr> {
    entity::visible(db, id)
        .await
        .map_err(|_| AppErr::message("note lookup failed"))?
        .ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "note not found"))
}

fn database(ctx: &AppCtx) -> Result<Arc<DatabaseConnection>, AppErr> {
    ctx.state::<DatabaseConnection>()
        .ok_or_else(|| AppErr::message("database connection unavailable"))
}

fn unavailable(message: &'static str) -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message)
}
