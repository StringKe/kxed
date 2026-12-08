use super::super::{check_dead_name, command_service as service};
use super::{stopped_note, ALL_ROWS};
use crate::task::{
    DeadLetterCursor, DeadLetterQuery, DeadLetterReplay, TaskControlError, TaskId, TaskLookupError,
    TaskPlugin, TaskService, TaskStatus, MAX_DEAD_LETTER_PAGE,
};
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeSet;
use std::future::Future;

#[derive(Command)]
#[command(
    name = "task dead retry",
    owners = [TaskPlugin],
    about = "Requeue dead letters by id, or every dead letter with --all (optionally limited by --name)",
    long_about = "Each dead letter is admitted as a new Task with the same declaration and input. The result lists the old and new ids and the number requeued as retried; rows that could not be requeued carry the error and the command exits 1. With --all the command handles up to 10000 dead letters per run; when more remain, the result carries the next cursor and --all --after <cursor> continues from it. A storage failure part-way prints the rows requeued so far and the next cursor to continue from, then the error."
)]
struct DeadRetry {
    #[arg(required_unless = "all", help = "Ids of the dead letters to requeue")]
    ids: Vec<TaskId>,
    #[arg(
        conflicts_with = "ids",
        help = "Requeue every dead letter, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only requeue dead letters of this declaration"
    )]
    name: Option<String>,
    #[arg(
        long,
        requires = "all",
        help = "With --all, the next cursor printed by the previous run"
    )]
    after: Option<DeadLetterCursor>,
    #[arg(help = "Preview dead letters that would be requeued without modifying storage")]
    dry_run: bool,
}

impl Command for DeadRetry {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        check_dead_name(&service, self.name.as_deref()).await?;
        if self.dry_run {
            return preview_retry(&service, &self.ids, self.all, self.name, self.after).await;
        }
        let mut replayed = Replayed::default();
        for id in self.ids {
            match service.requeue_dead(id).await {
                Ok(replaced) => replayed.replayed.push((id, replaced)),
                Err(error) => replayed.failed.push((id, error.to_string())),
            }
        }
        if self.all {
            let first = DeadLetterQuery {
                name: self.name,
                after: self.after,
                limit: MAX_DEAD_LETTER_PAGE,
            };
            replayed =
                replay_all(first, ALL_ROWS, |query| service.requeue_dead_letters(query)).await;
        }
        retry_outcome(replayed, ALL_ROWS)
    }
}

/// 一次运行重放的结果；`interrupted` 是翻页中途不属于单条死信的存储错误。
#[derive(Default)]
pub(super) struct Replayed {
    pub(super) replayed: Vec<(TaskId, TaskId)>,
    pub(super) failed: Vec<(TaskId, String)>,
    pub(super) next: Option<DeadLetterCursor>,
    pub(super) interrupted: Option<TaskControlError>,
}

/// 逐页重放到这一轮的末尾，或累计满 `max_rows` 行后停下并给出 `next`；每页按剩余额度收窄，行数不超过 `max_rows`。
/// 中途的存储错误不丢掉已重放的对照：它们已不是死信，新 id 只有这里看得到。
pub(super) async fn replay_all<F, Fut>(
    first: DeadLetterQuery,
    max_rows: usize,
    mut replay: F,
) -> Replayed
where
    F: FnMut(DeadLetterQuery) -> Fut,
    Fut: Future<Output = Result<DeadLetterReplay, TaskControlError>>,
{
    let mut done = Replayed::default();
    let mut query = first;
    loop {
        let handled = done.replayed.len() + done.failed.len();
        query.limit = query.limit.min(max_rows - handled);
        match replay(query.clone()).await {
            Ok(page) => {
                done.replayed.extend(page.replayed);
                let errors = page.failed.into_iter();
                done.failed
                    .extend(errors.map(|(id, error)| (id, error.to_string())));
                query.after = page.next;
                if let Some(error) = page.interrupted {
                    done.interrupted = Some(error);
                    break;
                }
            }
            Err(error) => {
                done.interrupted = Some(error);
                break;
            }
        }
        let handled = done.replayed.len() + done.failed.len();
        if query.after.is_none() || handled >= max_rows {
            break;
        }
    }
    done.next = query.after;
    done
}

/// 列固定为 old_id、new_id、error：重投成功的行 error 为空，没能重投的行 new_id 为空，有这种行时以 1 退出。
/// `retried` 是重投成功的行数，与 notify、search 的 retry 同名。被存储错误打断时已重投的行照常输出，再按那个错误退出；一行都没有时直接报错。
pub(super) fn retry_outcome(replayed: Replayed, max_rows: usize) -> Result<Output, AppErr> {
    let Replayed {
        replayed,
        failed,
        next,
        interrupted,
    } = replayed;
    if let (Some(error), true) = (interrupted, replayed.is_empty() && failed.is_empty()) {
        return Err(error.into());
    }
    let partial = !failed.is_empty();
    let stopped = next.is_some() && interrupted.is_none();
    let mut table = Table::new(["old_id", "new_id", "error"])
        .paged(next.map(|cursor| cursor.to_string()))
        .field("retried", replayed.len() as u64)
        .empty("No dead letters.");
    for (old, new) in replayed {
        table.push((old, new, Cell::Null));
    }
    for (id, error) in failed {
        table.push((id, Cell::Null, error));
    }
    if stopped {
        table = table.note(stopped_note(max_rows));
    }
    let output = Output::from(table);
    Ok(match interrupted {
        Some(error) => output.interrupted(error),
        None if partial => output.failed(),
        None => output,
    })
}

pub(in crate::task::commands) async fn preview_retry(
    service: &TaskService,
    ids: &[TaskId],
    all: bool,
    name: Option<String>,
    after: Option<DeadLetterCursor>,
) -> Result<Output, AppErr> {
    let (would_retry, next) = if all {
        let mut count = 0_u64;
        let mut query = DeadLetterQuery {
            name,
            after,
            limit: MAX_DEAD_LETTER_PAGE,
        };
        loop {
            let remaining = ALL_ROWS.saturating_sub(count as usize);
            query.limit = MAX_DEAD_LETTER_PAGE.min(remaining);
            let page = service.dead_letters(query.clone()).await?;
            count += page.letters.len() as u64;
            query.after = page.next;
            if query.after.is_none() || count as usize >= ALL_ROWS {
                break;
            }
        }
        (count, query.after)
    } else {
        let mut seen = BTreeSet::new();
        let mut count = 0_u64;
        for &id in ids {
            if !seen.insert(id) {
                continue;
            }
            match service.inspect_any(id).await {
                Ok(info) if info.status == TaskStatus::Dead => count += 1,
                Ok(_) | Err(TaskLookupError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        (count, None)
    };
    let mut record = Record::new()
        .field("dry_run", true)
        .field("would_retry", would_retry)
        .field("next", Cell::opt(next.map(|cursor| cursor.to_string())))
        .note("dry-run: no dead letters were requeued");
    if next.is_some() {
        record = record.note(stopped_note(ALL_ROWS));
    }
    Ok(record.into())
}
