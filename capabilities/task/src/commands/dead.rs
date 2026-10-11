use super::command_service as service;
use crate::{
    DeadLetter, DeadLetterCursor, DeadLetterQuery, TaskId, TaskPlugin, MAX_DEAD_LETTER_PAGE,
};
use kxed_core::command::{usage_error, Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};

// `--limit` 的范围写的是字面量，与存储的页上限对齐。
const _: () = assert!(MAX_DEAD_LETTER_PAGE == 256);

#[derive(Command)]
#[command(
    name = "task dead list",
    plugin = TaskPlugin,
    about = "List dead letters, oldest first, one page at a time"
)]
struct DeadList {
    #[arg(long, help = "Only list dead letters of this declaration")]
    name: Option<String>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
    #[arg(
        long,
        conflicts_with = "all",
        help = "The next cursor printed by the previous page"
    )]
    after: Option<DeadLetterCursor>,
    #[arg(help = "Keep reading pages until the last one")]
    all: bool,
}

impl Command for DeadList {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let service = service(&ctx)?;
        let mut letters = Vec::new();
        let mut after = self.after;
        loop {
            let query = DeadLetterQuery {
                name: self.name.clone(),
                after,
                limit: self.limit,
            };
            let page = service.dead_letters(query).await?;
            letters.extend(page.letters);
            after = page.next;
            if !self.all || after.is_none() {
                break;
            }
        }
        Ok(letters_table(letters, after).into())
    }
}

pub(super) fn letters_table(letters: Vec<DeadLetter>, next: Option<DeadLetterCursor>) -> Table {
    let mut table = Table::new(["id", "name", "dead_at", "code", "message"])
        .paged(next.map(|cursor| cursor.to_string()))
        .empty("No dead letters.");
    for letter in letters {
        let (code, message) = letter
            .failure
            .map(|failure| (failure.code, failure.message))
            .unzip();
        table.push([
            Cell::from(letter.id.to_string()),
            Cell::from(letter.name),
            Cell::from(letter.dead_at),
            Cell::opt(code),
            Cell::opt(message),
        ]);
    }
    table
}

#[derive(Command)]
#[command(
    name = "task dead retry",
    plugin = TaskPlugin,
    about = "Requeue dead letters by id, or every dead letter with --all (optionally limited by --name)",
    long_about = "Each dead letter is admitted as a new Task with the same declaration and input. The result lists the old and new ids; rows that could not be requeued carry the error and the command exits 1."
)]
struct DeadRetry {
    #[arg(help = "Ids of the dead letters to requeue")]
    ids: Vec<TaskId>,
    #[arg(conflicts_with = "ids", help = "Requeue every dead letter")]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only requeue dead letters of this declaration"
    )]
    name: Option<String>,
}

impl Command for DeadRetry {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        selection(&self.ids, self.all)?;
        let service = service(&ctx)?;
        let mut requeued = Vec::new();
        let mut failed = Vec::new();
        for id in self.ids {
            match service.requeue_dead(id).await {
                Ok(replaced) => requeued.push((id, replaced)),
                Err(error) => failed.push((id, error.to_string())),
            }
        }
        let mut after = None;
        let mut more = self.all;
        let mut aborted = None;
        while more {
            let query = DeadLetterQuery {
                name: self.name.clone(),
                after,
                limit: MAX_DEAD_LETTER_PAGE,
            };
            let replay = match service.requeue_dead_letters(query).await {
                Ok(replay) => replay,
                Err(error) if requeued.is_empty() && failed.is_empty() => return Err(error.into()),
                Err(error) => {
                    aborted = Some(error.to_string());
                    break;
                }
            };
            requeued.extend(replay.requeued);
            let errors = replay.failed.into_iter();
            failed.extend(errors.map(|(id, error)| (id, error.to_string())));
            after = replay.next;
            more = after.is_some();
        }
        Ok(retry_outcome(requeued, failed, aborted))
    }
}

/// 列固定为 old_id、new_id、error：重投成功的行 error 为空，没能重投的行 new_id 为空。有失败行时结果照常输出并以 1 退出，
/// 已重投的新 id 不会丢；`aborted` 是翻页中途的存储错误，占一行没有 id 的记录。
pub(super) fn retry_outcome(
    requeued: Vec<(TaskId, TaskId)>,
    failed: Vec<(TaskId, String)>,
    aborted: Option<String>,
) -> Output {
    let partial = !failed.is_empty() || aborted.is_some();
    let mut table = Table::new(["old_id", "new_id", "error"]).empty("No dead letters.");
    for (old, new) in requeued {
        table.push([
            Cell::from(old.to_string()),
            Cell::from(new.to_string()),
            Cell::Null,
        ]);
    }
    for (id, error) in failed {
        table.push([Cell::from(id.to_string()), Cell::Null, Cell::from(error)]);
    }
    if let Some(error) = aborted {
        table.push([Cell::Null, Cell::Null, Cell::from(error)]);
    }
    let output = Output::from(table);
    if partial {
        output.failed()
    } else {
        output
    }
}

#[derive(Command)]
#[command(
    name = "task dead purge",
    plugin = TaskPlugin,
    destructive,
    about = "Purge dead letters by id, or every dead letter with --all (optionally limited by --name)",
    long_about = "A purged dead letter cannot be requeued any more; the terminal-record retention path deletes it."
)]
struct DeadPurge {
    #[arg(help = "Ids of the dead letters to purge")]
    ids: Vec<TaskId>,
    #[arg(conflicts_with = "ids", help = "Purge every dead letter")]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only purge dead letters of this declaration"
    )]
    name: Option<String>,
}

impl Command for DeadPurge {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        selection(&self.ids, self.all)?;
        let service = service(&ctx)?;
        let mut purged = 0;
        for batch in self.ids.chunks(MAX_DEAD_LETTER_PAGE) {
            purged += service.purge_dead(batch.iter().copied()).await?;
        }
        let mut after = None;
        let mut more = self.all;
        while more {
            let query = DeadLetterQuery {
                name: self.name.clone(),
                after,
                limit: MAX_DEAD_LETTER_PAGE,
            };
            let page = service.dead_letters(query).await?;
            purged += service
                .purge_dead(page.letters.iter().map(|letter| letter.id))
                .await?;
            after = page.next;
            more = after.is_some();
        }
        Ok(Record::new().field("purged", purged).into())
    }
}

pub(super) fn selection(ids: &[TaskId], all: bool) -> Result<(), AppErr> {
    if ids.is_empty() && !all {
        return Err(usage_error("pass dead-letter ids or --all"));
    }
    Ok(())
}
