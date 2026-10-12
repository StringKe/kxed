//! 同步链路的运维命令。命令进程不运行后台 relay，`search relay run` 在这里手动推进一轮。

use crate::sync::{RelayReport, SyncRelay, SyncStatus};
use crate::SearchPlugin;
use kxed_core::command::{usage_error, Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::DatabaseCapability;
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
    plugin = SearchPlugin,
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
    plugin = SearchPlugin,
    about = "List the changes of an index that automatic retries gave up on, by id; when the result ends with `next`, pass it as --after to read the following page"
)]
struct SearchDeadList {
    #[arg(help = "Index name")]
    index: String,
    #[arg(long, default = 64, range = 1..=1000, help = "Most rows to list")]
    limit: u64,
    #[arg(
        long,
        value_name = "ID",
        help = "Only list dead letters whose id is greater than this one"
    )]
    after: Option<u64>,
}

impl Command for SearchDeadList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let index = known(&relay, self.index)?;
        // 多取一条只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let read = relay
            .search()
            .dead_letters(&index, self.after, self.limit + 1);
        let mut letters = read.await?;
        let limit = usize::try_from(self.limit).unwrap_or(usize::MAX);
        let more = letters.len() > limit;
        letters.truncate(limit);
        let next = letters
            .last()
            .filter(|_| more)
            .map(|last| last.id.to_string());
        let mut table = Table::new(["id", "key", "seq", "attempts", "failed_at", "reason"])
            .paged(next)
            .empty("No dead letters.");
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
    plugin = SearchPlugin,
    about = "Put every dead letter of an index back into the outbox with a new sequence; the serving relay syncs them again"
)]
struct SearchDeadRetry {
    #[arg(help = "Index name")]
    index: String,
}

impl Command for SearchDeadRetry {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let index = known(&relay, self.index)?;
        let replayed = relay.search().replay_dead_letters(&index).await?;
        Ok(Record::new()
            .field("index", index)
            .field("replayed", replayed)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "search relay run",
    plugin = SearchPlugin,
    about = "Claim and process one batch of outbox changes; leases keep it from writing what a serving relay writes"
)]
struct SearchRelayRun {}

impl Command for SearchRelayRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let report = relay(ctx)?.run_once().await?;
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
    })
}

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
