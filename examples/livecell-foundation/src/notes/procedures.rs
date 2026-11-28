//! 便签的页面动作都是 procedure：标题规则只写在 input 的 garde 上，Fly 的 modal、`/_rpc` 与进程内 `ctx.call` 共用。
//! `Notes` 经 `App::provide` 放进 AppState，函数体从 ctx 取同一份集合。

use super::{Notes, MAX_TITLE_CHARS};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Rename {
    #[garde(length(chars, min = 3, max = MAX_TITLE_CHARS))]
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct AppendSuffix {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<u64>,
    #[garde(length(chars, min = 1, max = MAX_TITLE_CHARS))]
    pub suffix: String,
}

/// 改一条便签的标题。
#[mutation(name = "notes.rename", public)]
pub(super) async fn rename_note(ctx: &AppCtx, input: WithId<u64, Rename>) -> Result<(), AppErr> {
    let (id, input) = input.into_parts();
    ctx.require_state::<Notes>()?.rename(id, &input.title)
}

/// 给选中的便签标题追加后缀，追加后超长时整批不改。
#[mutation(name = "notes.append_suffix", public)]
pub(super) async fn append_suffix(ctx: &AppCtx, input: AppendSuffix) -> Result<(), AppErr> {
    ctx.require_state::<Notes>()?
        .append_suffix(&input.ids, &input.suffix)
}

/// 新增一条样例便签。
#[mutation(name = "notes.add_sample", public)]
pub(super) async fn add_sample(ctx: &AppCtx) -> Result<u64, AppErr> {
    Ok(ctx.require_state::<Notes>()?.add_sample())
}

/// 把导出排进后台 Task，不等结果。
#[mutation(name = "notes.export", public)]
pub(super) async fn export_notes(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.submit(super::ExportNotes).await?;
    Ok(())
}
