use super::super::{check_dead_name, command_service as service};
use super::ALL_ROWS;
use crate::{
    DeadLetterPage, DeadLetterQuery, TaskControlError, TaskId, TaskPlugin, MAX_DEAD_LETTER_PAGE,
};
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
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
}

impl Command for DeadPurge {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        check_dead_name(&*service(ctx)?, self.name.as_deref()).await
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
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

/// 逐页读出再清除，到这一轮的末尾或读满 `max_rows` 条后停下：内存里只有当前页，上界约束的是一次运行占用存储的时间。
/// 游标按死信时刻与 id 定位，清掉当前页不影响下一页的起点；清掉的不再列出，所以续接就是重跑同一条命令。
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
