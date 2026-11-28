use super::{draft, visible, NoteView};
use kxed::prelude::*;
use kxed_plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set};
use kxed_plugins::seaorm::AppCtxDatabase;

const MAX_IMPORTED_NOTES: usize = 100;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct NoteEdit {
    id: i64,
    title: String,
    lock_version: i64,
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct NoteImport {
    titles: Vec<String>,
}

/// 请求带回读出记录时的 `lock_version`；期间别人改过或删掉时 409 `database_version_conflict`，不覆盖对方的修改。
#[mutation(name = "notes.update", put = "/private/notes/{id}")]
pub(crate) async fn update_note(ctx: &AppCtx, input: NoteEdit) -> Result<NoteView, AppErr> {
    let db = ctx.db()?;
    visible(&db, input.id).await?;
    let mut change = draft(input.title)?;
    change.id = Set(input.id);
    change.lock_version = Set(input.lock_version);
    Ok(change.update_checked(&db).await?.into())
}

/// 整批在一个事务里写入，任一条标题不合格时已写入的行一起回滚。
/// 冲突时闭包整段重放，所以标题在闭包里 clone 后再 move 进 `async` 块。
#[mutation(name = "notes.import", post = "/private/notes/import", status = 201)]
pub(crate) async fn import_notes(ctx: &AppCtx, input: NoteImport) -> Result<Vec<NoteView>, AppErr> {
    if input.titles.is_empty() || input.titles.len() > MAX_IMPORTED_NOTES {
        return Err(AppErr::bad_request(format!(
            "titles must contain between 1 and {MAX_IMPORTED_NOTES} entries"
        )));
    }
    ctx.transaction(3, |txn| {
        let titles = input.titles.clone();
        async move {
            let mut notes = Vec::with_capacity(titles.len());
            for title in titles {
                let note = draft(title)?.insert(&*txn).await?;
                notes.push(NoteView::from(note));
            }
            Ok::<_, AppErr>(notes)
        }
    })
    .await
}
