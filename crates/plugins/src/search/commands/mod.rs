//! 同步链路的运维命令。命令进程不运行后台 relay，`search relay run` 在这里手动推进一轮。

mod dry_run;
mod outbox;

use crate::seaorm::DatabaseCapability;
use crate::search::sync::{DeadLetterReplay, RelayReport, SyncRelay, SyncStatus, MAX_REPLAY_ROWS};
use crate::search::SearchPlugin;
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, usage_error, Cell, Command, Output, Record, Table,
};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

kxed_core::command_group!("search", "Inspect search index synchronization");
kxed_core::command_group!(
    "search dead",
    "List and requeue synchronization dead letters"
);
kxed_core::command_group!("search relay", "Run the synchronization relay");

#[derive(Command)]
#[command(
    name = "search status",
    owners = [SearchPlugin],
    about = "Show the sync backlog, dead letters and latest import of each index"
)]
struct SearchStatus {
    #[arg(help = "Only this index; lists every registered index when omitted")]
    index: Option<String>,
}

impl Command for SearchStatus {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let indexes = match self.index {
            Some(index) => vec![known(&relay, index)?],
            None => relay.indexes().map(str::to_owned).collect(),
        };
        let mut table = Table::new([
            "index",
            "pending",
            "oldest_pending",
            "dead_letters",
            "import",
        ])
        .empty("No search indexes are registered.");
        for index in indexes {
            let status = relay.search().sync_status(&index).await?;
            table.push(status_row(index, status));
        }
        Ok(table.into())
    }
}

fn status_row(index: String, status: SyncStatus) -> [Cell; 5] {
    let import = status
        .import
        .map(|import| format!("{} ({} rows)", import.state.as_str(), import.rows));
    [
        index.into(),
        status.pending.into(),
        Cell::opt(status.oldest_pending.map(|age| age.as_secs())),
        status.dead_letters.into(),
        Cell::opt(import),
    ]
}

#[derive(Command)]
#[command(
    name = "search dead list",
    owners = [SearchPlugin],
    about = "List the changes of an index that automatic retries gave up on, by id; when the result ends with `next`, pass it as --after to read the following page"
)]
struct SearchDeadList {
    #[arg(help = "Index name")]
    index: String,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
    #[arg(
        long,
        value_name = "ID",
        help = "Only list dead letters whose id is greater than this one"
    )]
    after: Option<u64>,
}

const _: () = assert_page_limits(64, 256);

impl Command for SearchDeadList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let index = known(&relay, self.index)?;
        // 多取一条只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let wanted = self.limit as u64 + 1;
        let read = relay.search().dead_letters(&index, self.after, wanted);
        let (letters, more) = page_of(read.await?, self.limit);
        let next = letters
            .last()
            .filter(|_| more)
            .map(|last| last.id.to_string());
        let mut table = Table::new(["id", "key", "seq", "attempts", "failed_at", "reason"])
            .paged(next)
            .empty(empty_page("dead letters", self.after.is_some()));
        for letter in letters {
            table.push([
                letter.id.into(),
                letter.key.into(),
                letter.seq.into(),
                letter.attempts.into(),
                letter.failed_at.into(),
                letter.reason.into(),
            ]);
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "search dead retry",
    owners = [SearchPlugin],
    about = "Put dead letters of an index back into the outbox by id, or every dead letter of the index with --all; the serving relay syncs them again with a new sequence",
    long_about = "Ids that do not exist in the index are skipped. With --all the command handles up to 10000 dead letters per run, and only those that existed when it started; when more remain, the result carries `next` and --all --after <next> continues from it. A storage failure part-way prints the number requeued so far and then the error."
)]
struct SearchDeadRetry {
    #[arg(help = "Index name")]
    index: String,
    #[arg(required_unless = "all", help = "Ids of the dead letters to requeue")]
    ids: Vec<u64>,
    #[arg(
        conflicts_with = "ids",
        help = "Requeue every dead letter of the index, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        value_name = "ID",
        requires = "all",
        help = "With --all, the next id printed by the previous run"
    )]
    after: Option<u64>,
    #[arg(help = "Preview dead letters that would be requeued without modifying storage")]
    dry_run: bool,
}

impl Command for SearchDeadRetry {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let index = known(&relay, self.index)?;
        if self.dry_run {
            return dry_run::preview_dead_retry(&relay, index, &self.ids, self.all, self.after)
                .await;
        }
        let search = relay.search();
        let replay = if self.all {
            let read = search.replay_dead_letters(&index, self.after, MAX_REPLAY_ROWS);
            read.await
        } else {
            search.replay_dead_letters_by_id(&index, &self.ids).await
        };
        retry_outcome(index, replay)
    }
}

/// 重放过的 dead letter 已经回到 outbox：被存储错误打断时先给出已重放的条数，再按那个错误退出；一条都没重放时直接报错。
fn retry_outcome(index: String, replay: DeadLetterReplay) -> Result<Output, AppErr> {
    let mut record = Record::new()
        .field("index", index)
        .field("retried", replay.replayed)
        .field("next", Cell::opt(replay.next));
    if replay.next.is_some() {
        record = record.note(format!(
            "stopped after {MAX_REPLAY_ROWS} dead letters; pass next to --all --after to continue"
        ));
    }
    match replay.interrupted {
        Some(error) if replay.replayed == 0 => Err(error.into()),
        Some(error) => Ok(Output::from(record).interrupted(error)),
        None => Ok(record.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{retry_outcome, DeadLetterReplay};
    use crate::search::SearchError;
    use serde_json::json;

    /// 中途的存储错误不丢掉已提交的部分：结果照常给出并带着那个错误；一条都没重放时只有错误。
    #[test]
    fn an_interrupted_retry_reports_what_it_requeued_before_the_error() {
        let interrupted = DeadLetterReplay {
            replayed: 500,
            next: None,
            interrupted: Some(SearchError::Unavailable),
        };
        let output = retry_outcome("articles".to_owned(), interrupted).unwrap();
        assert!(output.is_failed());
        assert!(output.error().is_some());
        assert_eq!(
            output.to_json(),
            json!({ "index": "articles", "retried": 500, "next": null })
        );

        let stopped = DeadLetterReplay {
            replayed: 10_000,
            next: Some(42),
            interrupted: None,
        };
        let output = retry_outcome("articles".to_owned(), stopped).unwrap();
        assert!(!output.is_failed());
        assert_eq!(output.to_json()["next"], json!(42));

        let nothing = DeadLetterReplay {
            interrupted: Some(SearchError::Unavailable),
            ..DeadLetterReplay::default()
        };
        assert!(retry_outcome("articles".to_owned(), nothing).is_err());
    }
}

#[derive(Command)]
#[command(
    name = "search relay run",
    owners = [SearchPlugin],
    about = "Claim and process one batch of outbox changes; leases keep it from writing what a serving relay writes"
)]
struct SearchRelayRun {
    #[arg(help = "Inspect pending outbox rows without claiming or syncing them")]
    dry_run: bool,
}

impl Command for SearchRelayRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        if self.dry_run {
            return dry_run::preview_relay_run(&relay).await;
        }
        let report = relay.run_once().await?;
        Ok(report_record(report).into())
    }
}

fn report_record(report: RelayReport) -> Record {
    Record::new()
        .field("claimed", report.claimed)
        .field("keys", report.keys)
        .field("applied", report.applied)
        .field("ignored", report.ignored)
        .field("retried", report.retried)
        .field("dead_lettered", report.dead_lettered)
        .field("reissued", report.reissued)
        .field("abandoned", report.abandoned)
        .field("written", report.written)
        .field("unavailable", report.unavailable)
}

/// outbox、死信与导入记录都在 `SeaOrmPlugin` 的库里：内存库上命令进程读到的是自己的空表。
fn relay(ctx: &AppCtx) -> Result<Arc<SyncRelay>, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    ctx.state::<SyncRelay>().ok_or_else(|| {
        AppErr::unprocessable(
            "SearchPlugin::with_sync(..) is not registered: register SearchPlugin::new().with_sync(registry) and set search.sync.enabled = true",
        )
        .with_code(SYNC_NOT_REGISTERED)
    })
}

/// plugin 已注册、命令需要的那项登记缺失：422 加稳定 code，与 `migrate` 缺 Migrator 同一口径。
const SYNC_NOT_REGISTERED: &str = "search_sync_not_registered";

fn known(relay: &SyncRelay, index: String) -> Result<String, AppErr> {
    if relay.indexes().any(|registered| registered == index) {
        return Ok(index);
    }
    let registered: Vec<&str> = relay.indexes().collect();
    Err(usage_error(format!(
        "search index {index:?} is not registered with SearchPlugin::with_sync; registered: {}",
        registered.join(", ")
    )))
}
