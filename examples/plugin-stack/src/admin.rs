//! 一次性管理命令：与服务进程共用配置、数据库与 Task 存储，命令进程不领取 Task，提交的 Task 由服务进程执行。

use crate::notes::TouchNote;
use kxed::prelude::*;
use kxed::task::TaskId;

/// `touch-note <id>`：提交一次 TouchNote 后返回 TaskId。迁移由 `SeaOrmPlugin::migrate` 在命令进程的 start 里照常执行。
pub async fn touch_note(loader: ConfigLoader, id: i64) -> kxed::Result<TaskId> {
    crate::compose()
        .config(loader)
        .run_command(move |ctx| async move {
            let handle = ctx.submit(TouchNote { id }).await?;
            Ok(handle.id())
        })
        .await
}

/// 命令行第一个参数是已知命令时执行它并返回 `Some`，否则返回 `None` 让 main 启动服务进程。
pub async fn dispatch(mut args: impl Iterator<Item = String>) -> Option<kxed::Result<()>> {
    match args.next().as_deref() {
        Some("touch-note") => Some(touch_note_from(args.next()).await),
        _ => None,
    }
}

async fn touch_note_from(id: Option<String>) -> kxed::Result<()> {
    let id: i64 = id.ok_or("usage: touch-note <id>")?.parse()?;
    let task = touch_note(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")), id).await?;
    println!("submitted {task}");
    Ok(())
}
