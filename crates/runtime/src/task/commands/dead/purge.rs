use super::super::{check_dead_name, command_service as service};
use super::ALL_ROWS;
use crate::task::{
    DeadLetterPage, DeadLetterQuery, TaskControlError, TaskId, TaskLookupError, TaskPlugin,
    TaskService, TaskStatus, MAX_DEAD_LETTER_PAGE,
};
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeSet;
use std::future::Future;

#[derive(Command)]
#[command(
    name = "task dead purge",
    owners = [TaskPlugin],
    destructive,
    about = "Purge dead letters by id, or every dead letter with --all (optionally limited by --name)",
    long_about = "A purged dead letter cannot be requeued any more; the terminal-record retention path deletes it. With --all the command reads and purges one page at a time, up to 10000 dead letters per run; when more remain, the result says so and running the same command again purges the next 10000. A storage failure part-way prints the number purged so far and then the error."
)]
struct DeadPurge {
    #[arg(required_unless = "all", help = "Ids of the dead letters to purge")]
    ids: Vec<TaskId>,
    #[arg(
        conflicts_with = "ids",
        help = "Purge every dead letter, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only purge dead letters of this declaration"
    )]
    name: Option<String>,
    #[arg(help = "Preview dead letters that would be purged without modifying storage")]
    dry_run: bool,
}

impl Command for DeadPurge {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        check_dead_name(&*service(ctx)?, self.name.as_deref()).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        if self.dry_run {
            return preview_purge(&service, &self.ids, self.all, self.name).await;
        }
        let mut done = Purged::default();
        for batch in self.ids.chunks(MAX_DEAD_LETTER_PAGE) {
            match service.purge_dead(batch.iter().copied()).await {
                Ok(count) => done.purged += count,
                Err(error) => {
                    done.aborted = Some(error);
                    break;
                }
            }
        }
        if self.all {
            done = purge_all(
                self.name,
                ALL_ROWS,
                |query| service.dead_letters(query),
                |ids| service.purge_dead(ids),
            )
            .await;
        }
        purge_outcome(done, ALL_ROWS)
    }
}

/// 一次运行清除的条数；`more` 是因上界停下时后面还有死信，`aborted` 是中途的存储错误。
#[derive(Default)]
pub(super) struct Purged {
    pub(super) purged: u64,
    pub(super) more: bool,
    pub(super) aborted: Option<TaskControlError>,
}

/// 逐页读取并清除死信直至末尾或达到 `max_rows` 上限；游标按死信时刻与 ID 定位，已清除项脱离列表，再次运行命令即可续接。
pub(super) async fn purge_all<L, ListFut, P, PurgeFut>(
    name: Option<String>,
    max_rows: usize,
    mut list: L,
    mut purge: P,
) -> Purged
where
    L: FnMut(DeadLetterQuery) -> ListFut,
    ListFut: Future<Output = Result<DeadLetterPage, TaskControlError>>,
    P: FnMut(Vec<TaskId>) -> PurgeFut,
    PurgeFut: Future<Output = Result<u64, TaskControlError>>,
{
    let mut done = Purged::default();
    let mut read = 0_usize;
    let mut query = DeadLetterQuery {
        name,
        after: None,
        limit: MAX_DEAD_LETTER_PAGE,
    };
    loop {
        query.limit = query.limit.min(max_rows - read);
        let page = match list(query.clone()).await {
            Ok(page) => page,
            Err(error) => {
                done.aborted = Some(error);
                break;
            }
        };
        let ids: Vec<TaskId> = page.letters.iter().map(|letter| letter.id).collect();
        read += ids.len();
        if !ids.is_empty() {
            match purge(ids).await {
                Ok(count) => done.purged += count,
                Err(error) => {
                    done.aborted = Some(error);
                    break;
                }
            }
        }
        query.after = page.next;
        if query.after.is_none() {
            break;
        }
        if read >= max_rows {
            done.more = true;
            break;
        }
    }
    done
}

/// 清除不可恢复：被存储错误打断时先给出已清除的条数，再按那个错误退出；一条都没清掉时直接报错。
/// 因上界停下时 `more` 为 true，并在结果后说明怎样续接。
pub(super) fn purge_outcome(done: Purged, max_rows: usize) -> Result<Output, AppErr> {
    let mut record = Record::new()
        .field("purged", done.purged)
        .field("more", done.more);
    if done.more {
        record = record.note(format!(
            "stopped after {max_rows} dead letters; run the same command again to purge the rest"
        ));
    }
    let output = Output::from(record);
    match done.aborted {
        Some(error) if done.purged == 0 => Err(error.into()),
        Some(error) => Ok(output.interrupted(error)),
        None => Ok(output),
    }
}

pub(in crate::task::commands) async fn preview_purge(
    service: &TaskService,
    ids: &[TaskId],
    all: bool,
    name: Option<String>,
) -> Result<Output, AppErr> {
    let (would_purge, more) = if all {
        let mut count = 0_u64;
        let mut more = false;
        let mut query = DeadLetterQuery {
            name,
            after: None,
            limit: MAX_DEAD_LETTER_PAGE,
        };
        loop {
            let remaining = ALL_ROWS.saturating_sub(count as usize);
            query.limit = MAX_DEAD_LETTER_PAGE.min(remaining);
            let page = service.dead_letters(query.clone()).await?;
            count += page.letters.len() as u64;
            query.after = page.next;
            if query.after.is_none() {
                break;
            }
            if count as usize >= ALL_ROWS {
                more = true;
                break;
            }
        }
        (count, more)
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
        (count, false)
    };
    let mut record = Record::new()
        .field("dry_run", true)
        .field("would_purge", would_purge)
        .field("more", more)
        .note("dry-run: no dead letters were purged");
    if more {
        record = record.note(format!(
            "stopped after {ALL_ROWS} dead letters; run the same command again to purge the rest"
        ));
    }
    Ok(record.into())
}
