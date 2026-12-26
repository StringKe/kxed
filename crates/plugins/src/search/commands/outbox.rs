//! 改索引名或删掉实体后旧名字下的行没有进程处理：列出各索引名的积压并标出本 binary 是否登记，再按名字清除未登记的。

use super::relay;
use crate::search::sync::{NamedBacklog, Purged, backlogs_within, purge_within};
use crate::search::{SearchError, SearchPlugin};
use kxed_core::command::{Cell, Command, Output, Record, Table, usage_error};
use kxed_core::{AppCtx, AppErr};

kxed_core::command_group!(
    "search outbox",
    "List and purge outbox rows of index names this binary does not register"
);

#[derive(Command)]
#[command(
    name = "search outbox list",
    owners = [SearchPlugin],
    about = "Show every index name that has outbox rows or dead letters, and whether this binary registers it",
    long_about = "Rows of an index name nobody registers, such as the old name after a rename, are never synced and keep counting as backlog; purge them with search outbox purge once no process of the old version runs."
)]
struct SearchOutboxList {}

impl Command for SearchOutboxList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        let tables = relay.store().sql_tables().ok_or_else(|| {
            SearchError::unsupported("custom SearchSyncStore does not support SQL outbox list")
        })?;
        let named = backlogs_within(&**relay.search().database(), tables).await?;
        let mut table = Table::new([
            "index",
            "registered",
            "pending",
            "oldest_pending",
            "dead_letters",
        ])
        .empty("The outbox and dead letter tables are empty.");
        for (index, backlog) in named {
            let registered = relay.indexes().any(|known| known == index);
            table.push(row(index, registered, backlog));
        }
        Ok(table.into())
    }
}

fn row(index: String, registered: bool, backlog: NamedBacklog) -> [Cell; 5] {
    [
        index.into(),
        registered.into(),
        backlog.pending.into(),
        Cell::opt(backlog.oldest_pending.map(|age| age.as_secs())),
        backlog.dead_letters.into(),
    ]
}

/// 删除的是从此不会同步的行，但误删登记中的索引会丢变更，所以只收未登记的名字，并且是 `destructive`。
#[derive(Command)]
#[command(
    name = "search outbox purge",
    owners = [SearchPlugin],
    destructive,
    about = "Delete the outbox rows and dead letters of an index name this binary does not register",
    long_about = "Run it after every process of the version that registered the name has stopped; a registered index is refused. A storage failure part-way prints the numbers deleted so far and then the error; running the command again continues."
)]
struct SearchOutboxPurge {
    #[arg(help = "Index name that no longer appears in SearchPlugin::with_sync")]
    index: String,
    #[arg(
        help = "Preview outbox rows and dead letters that would be purged without deleting them"
    )]
    dry_run: bool,
}

impl Command for SearchOutboxPurge {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let relay = relay(ctx)?;
        if relay.indexes().any(|known| known == self.index) {
            return Err(usage_error(format!(
                "search index {:?} is registered with SearchPlugin::with_sync; the relay syncs its rows",
                self.index
            )));
        }
        if self.dry_run {
            return super::dry_run::preview_outbox_purge(&relay, self.index).await;
        }
        let tables = relay.store().sql_tables().ok_or_else(|| {
            SearchError::unsupported("custom SearchSyncStore does not support SQL outbox purge")
        })?;
        let purged = purge_within(&**relay.search().database(), tables, &self.index).await;
        purge_outcome(self.index, purged)
    }
}

fn purge_outcome(index: String, purged: Purged) -> Result<Output, AppErr> {
    let record = Record::new()
        .field("index", index)
        .field("outbox", purged.outbox)
        .field("dead_letters", purged.dead_letters);
    match purged.interrupted {
        Some(error) if purged.outbox == 0 && purged.dead_letters == 0 => Err(error.into()),
        Some(error) => Ok(Output::from(record).interrupted(error)),
        None => Ok(record.into()),
    }
}
