use super::{store, MAX_ROWS};
use crate::notify::store::RecipientUpdate;
use crate::notify::NotifyPlugin;
use kxed_core::command::{usage_error, Command, Output, Record};
use kxed_core::{AppCtx, AppErr, GuardName};

kxed_core::command_group!(
    "notify recipient",
    "Rewrite notification recipients stored in an older format"
);

#[derive(Command)]
#[command(
    name = "notify recipient update",
    owners = [NotifyPlugin],
    about = "Rewrite user recipients stored before connection uids carried a guard into <guard>:<subject>, across the inbox, the outbox and the dead letters",
    long_about = "Rows written by Recipient::user before the upgrade keep the bare subject and are invisible to the upgraded Recipient::user. --guard names the guard those rows belonged to, normally auth.default_guard at the time they were written. Rewritten rows no longer match, so running the command again only handles rows that are still in the old format, including rows that old processes wrote during a rolling upgrade. One run rewrites up to 10000 rows; when `more` is true run the same command again. A storage failure part-way prints the number rewritten so far and then the error."
)]
struct NotifyRecipientUpdate {
    #[arg(long, value_name = "GUARD", help = "Guard the old rows belonged to")]
    guard: String,
}

impl Command for NotifyRecipientUpdate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let guard = GuardName::new(self.guard.as_str())
            .map_err(|error| usage_error(format!("--guard: {error}")))?;
        let update = store(ctx)?.update_legacy_recipients(&guard, MAX_ROWS).await;
        update_outcome(update)
    }
}

/// 已改写的批次已经提交：被存储错误打断时先给出改写的条数，再按那个错误退出；一条都没改写时直接报错。
fn update_outcome(update: RecipientUpdate) -> Result<Output, AppErr> {
    let mut record = Record::new()
        .field("updated", update.updated)
        .field("more", update.more);
    if update.more {
        record = record.note(format!(
            "stopped after {MAX_ROWS} rows; run the same command again to rewrite the rest"
        ));
    }
    match update.interrupted {
        Some(error) if update.updated == 0 => Err(error.into()),
        Some(error) => Ok(Output::from(record).interrupted(error)),
        None => Ok(record.into()),
    }
}
