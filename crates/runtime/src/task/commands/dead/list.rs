use super::super::{check_dead_name, command_service as service};
use super::{stopped_note, ALL_ROWS};
use crate::task::{
    DeadLetter, DeadLetterCursor, DeadLetterPage, DeadLetterQuery, TaskControlError, TaskPlugin,
};
use kxed_core::command::{assert_page_limits, empty_page, Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr};
use std::future::Future;

#[derive(Command)]
#[command(
    name = "task dead list",
    owners = [TaskPlugin],
    about = "List dead letters, oldest first, one page at a time",
    long_about = "With --all the command keeps reading pages, up to 10000 rows per run; when more remain, the result carries the next cursor and --all --after <cursor> continues from it."
)]
struct DeadList {
    #[arg(long, help = "Only list dead letters of this declaration")]
    name: Option<String>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
    #[arg(
        long,
        value_name = "CURSOR",
        help = "The next cursor printed by the previous page"
    )]
    after: Option<DeadLetterCursor>,
    #[arg(help = "Keep reading pages until the last one, at most 10000 rows per run")]
    all: bool,
}

impl Command for DeadList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        check_dead_name(&service, self.name.as_deref()).await?;
        let first = DeadLetterQuery {
            name: self.name,
            after: self.after,
            limit: self.limit,
        };
        let continued = first.after.is_some();
        let (letters, next) = read_letters(first, self.all, ALL_ROWS, |query| {
            service.dead_letters(query)
        })
        .await?;
        let table = listed(letters, next, self.all, ALL_ROWS);
        Ok(table.empty(empty_page("dead letters", continued)).into())
    }
}

const _: () = assert_page_limits(64, 256);

/// 不带 `all` 只读一页；带 `all` 读到这一轮的末尾，或累计满 `max_rows` 行后停下，这时 `next` 非空。
/// 末页按剩余额度收窄，行数不超过 `max_rows`。
pub(super) async fn read_letters<F, Fut>(
    first: DeadLetterQuery,
    all: bool,
    max_rows: usize,
    mut page: F,
) -> Result<(Vec<DeadLetter>, Option<DeadLetterCursor>), TaskControlError>
where
    F: FnMut(DeadLetterQuery) -> Fut,
    Fut: Future<Output = Result<DeadLetterPage, TaskControlError>>,
{
    let mut letters = Vec::new();
    let mut query = first;
    loop {
        if all {
            query.limit = query.limit.min(max_rows - letters.len());
        }
        let read = page(query.clone()).await?;
        letters.extend(read.letters);
        query.after = read.next;
        if !all || query.after.is_none() || letters.len() >= max_rows {
            return Ok((letters, query.after));
        }
    }
}

/// `--all` 因上界停下时在表后说明怎样续读；单页的 `next` 是分页的常态，不另说明。
pub(super) fn listed(
    letters: Vec<DeadLetter>,
    next: Option<DeadLetterCursor>,
    all: bool,
    max_rows: usize,
) -> Table {
    let stopped = all && next.is_some();
    let table = letters_table(letters, next);
    if stopped {
        table.note(stopped_note(max_rows))
    } else {
        table
    }
}

pub(super) fn letters_table(letters: Vec<DeadLetter>, next: Option<DeadLetterCursor>) -> Table {
    let mut table = Table::new(["id", "name", "failed_at", "code", "message"])
        .paged(next.map(|cursor| cursor.to_string()))
        .empty("No dead letters.");
    for letter in letters {
        let (code, message) = letter
            .failure
            .map(|failure| (failure.code, failure.message))
            .unzip();
        table.push((
            letter.id,
            letter.name,
            letter.failed_at,
            Cell::opt(code),
            Cell::opt(message),
        ));
    }
    table
}
