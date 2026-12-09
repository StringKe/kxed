//! 通知投递的运维命令。命令进程不运行 relay 也没有连接，outbox 由服务进程消费。

mod dry_run;

use crate::notify::store::{
    ChannelStatus, DeadLetterReplay, NotifyStore, MAX_PURGE_IDS, MAX_REPLAY_ROWS,
};
use crate::notify::{NotifyError, NotifyPlugin};
use crate::seaorm::DatabaseCapability;
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, Cell, Command, Output, Record, Table, MAX_RUN_ROWS,
};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

const MAX_ROWS: u64 = MAX_RUN_ROWS as u64;

kxed_core::command_group!("notify", "Inspect notification delivery");
kxed_core::command_group!(
    "notify dead",
    "List, requeue and purge notification dead letters"
);

#[derive(Command)]
#[command(
    name = "notify status",
    owners = [NotifyPlugin],
    about = "Show the delivery backlog and dead letters of each notification channel"
)]
struct NotifyStatus {}

impl Command for NotifyStatus {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let mut table = Table::new(["channel", "pending", "oldest_pending", "dead_letters"]);
        for status in store(ctx)?.status().await? {
            table.push(status_row(status));
        }
        Ok(table.into())
    }
}

fn status_row(status: ChannelStatus) -> [Cell; 4] {
    [
        status.channel.into(),
        status.pending.into(),
        Cell::opt(status.oldest_pending.map(|age| age.as_secs())),
        status.dead_letters.into(),
    ]
}

#[derive(Command)]
#[command(
    name = "notify dead list",
    owners = [NotifyPlugin],
    about = "List the channel deliveries that automatic retries gave up on, by id; when the result ends with `next`, pass it as --after to read the following page"
)]
struct NotifyDeadList {
    #[arg(long, help = "Only list dead letters of this channel")]
    channel: Option<String>,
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

impl Command for NotifyDeadList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let store = store(ctx)?;
        // 多取一条只为判断后面还有没有：有才给出 `next`，脚本读到 `null` 就停。
        let wanted = self.limit as u64 + 1;
        let read = store.dead_letters(self.channel.as_deref(), self.after, wanted);
        let (letters, more) = page_of(read.await?, self.limit);
        let next = letters
            .last()
            .filter(|_| more)
            .map(|last| last.id.to_string());
        let columns = [
            "id",
            "channel",
            "recipient",
            "name",
            "notification",
            "attempts",
            "failed_at",
            "reason",
        ];
        let mut table = Table::new(columns)
            .paged(next)
            .empty(empty_page("dead letters", self.after.is_some()));
        for letter in letters {
            let recipient = format!("{}:{}", letter.recipient.kind(), letter.recipient.id());
            table.push([
                Cell::from(letter.id),
                letter.channel.into(),
                recipient.into(),
                letter.name.into(),
                letter.notification_id.into(),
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
    name = "notify dead retry",
    owners = [NotifyPlugin],
    about = "Put dead letters back into the outbox by id, or every dead letter with --all (optionally limited by --channel); attempts restart from zero and the serving relay delivers them again",
    long_about = "Ids that do not exist are skipped. With --all the command handles up to 10000 dead letters per run, and only those that existed when it started; when more remain, the result carries `next` and --all --after <next> continues from it. A storage failure part-way prints the number requeued so far and then the error."
)]
struct NotifyDeadRetry {
    #[arg(required_unless = "all", help = "Ids of the dead letters to requeue")]
    ids: Vec<u64>,
    #[arg(
        conflicts_with = "ids",
        help = "Requeue every dead letter, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only requeue dead letters of this channel"
    )]
    channel: Option<String>,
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

impl Command for NotifyDeadRetry {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let store = store(ctx)?;
        if self.dry_run {
            return dry_run::preview_retry(
                &store,
                &self.ids,
                self.all,
                self.channel.as_deref(),
                self.after,
            )
            .await;
        }
        let replay = if self.all {
            let channel = self.channel.as_deref();
            store
                .replay_dead_letters(channel, self.after, MAX_REPLAY_ROWS)
                .await
        } else {
            store.replay_dead_letters_by_id(&self.ids).await
        };
        retry_outcome(replay)
    }
}

/// 重放过的死信已经回到 outbox：被存储错误打断时先给出已重放的条数，再按那个错误退出；一条都没重放时直接报错。
fn retry_outcome(replay: DeadLetterReplay) -> Result<Output, AppErr> {
    let mut record = Record::new()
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

#[derive(Command)]
#[command(
    name = "notify dead purge",
    owners = [NotifyPlugin],
    destructive,
    about = "Delete dead letters by id, or every dead letter with --all (optionally limited by --channel)",
    long_about = "A purged dead letter cannot be retried any more. The serving relay already deletes dead letters older than notify.dead_letter_retention; this command is for removing them sooner. With --all the command deletes up to 10000 dead letters per run; when more remain, the result says so and running the same command again deletes the next ones. A storage failure part-way prints the number deleted so far and then the error."
)]
struct NotifyDeadPurge {
    #[arg(required_unless = "all", help = "Ids of the dead letters to purge")]
    ids: Vec<u64>,
    #[arg(
        conflicts_with = "ids",
        help = "Purge every dead letter, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only purge dead letters of this channel"
    )]
    channel: Option<String>,
    #[arg(help = "Preview dead letters that would be purged without modifying storage")]
    dry_run: bool,
}

/// 一次运行删除的条数；`more` 是因上界停下时后面还有死信，`aborted` 是中途的存储错误。
#[derive(Default)]
struct Purged {
    purged: u64,
    more: bool,
    aborted: Option<NotifyError>,
}

impl Command for NotifyDeadPurge {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let store = store(ctx)?;
        if self.dry_run {
            return dry_run::preview_purge(&store, &self.ids, self.all, self.channel.as_deref())
                .await;
        }
        let mut done = Purged::default();
        for batch in self.ids.chunks(MAX_PURGE_IDS) {
            match store.purge_dead_letters(batch).await {
                Ok(count) => done.purged += count,
                Err(error) => {
                    done.aborted = Some(error);
                    break;
                }
            }
        }
        if self.all {
            if let Err(error) = purge_all(&store, self.channel.as_deref(), &mut done).await {
                done.aborted = Some(error);
            }
        }
        purge_outcome(done)
    }
}

/// 逐页读出再删除，到末尾或读满 `MAX_RUN_ROWS` 条后停下；已删条目不会再次出现在列表里，重跑同一条命令即可续接。
async fn purge_all(
    store: &NotifyStore,
    channel: Option<&str>,
    done: &mut Purged,
) -> Result<(), NotifyError> {
    let mut after = None;
    let mut read = 0_u64;
    while read < MAX_ROWS {
        let wanted = (MAX_PURGE_IDS as u64).min(MAX_ROWS - read);
        let letters = store.dead_letters(channel, after, wanted).await?;
        let ids: Vec<u64> = letters.iter().map(|letter| letter.id).collect();
        read += ids.len() as u64;
        done.purged += store.purge_dead_letters(&ids).await?;
        after = ids.last().copied();
        if (ids.len() as u64) < wanted {
            return Ok(());
        }
    }
    done.more = !store.dead_letters(channel, after, 1).await?.is_empty();
    Ok(())
}

/// 删除不可恢复：被存储错误打断时先给出本轮删掉的条数，再按该错误退出；零条删掉时直接报错。
fn purge_outcome(done: Purged) -> Result<Output, AppErr> {
    let mut record = Record::new()
        .field("purged", done.purged)
        .field("more", done.more);
    if done.more {
        record = record.note(format!(
            "stopped after {MAX_ROWS} dead letters; run the same command again to purge the rest"
        ));
    }
    let output = Output::from(record);
    match done.aborted {
        Some(error) if done.purged == 0 => Err(error.into()),
        Some(error) => Ok(output.interrupted(error)),
        None => Ok(output),
    }
}

/// 默认 SQL 后端的三张表在 `SeaOrmPlugin` 的库里：内存库上命令进程读到的是自己的空表；自定义后端不强绑 `SeaOrmPlugin`。
fn store(ctx: &AppCtx) -> Result<Arc<NotifyStore>, AppErr> {
    let store = ctx.require_state::<NotifyStore>()?;
    if store.database().is_some() {
        DatabaseCapability::require_shared(ctx)?;
    }
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::{retry_outcome, DeadLetterReplay};
    use crate::notify::NotifyError;
    use serde_json::json;

    /// 中途的存储错误不丢掉已提交的部分：结果照常给出并带着那个错误；一条都没重放时只有错误。
    #[test]
    fn an_interrupted_retry_reports_what_it_requeued_before_the_error() {
        let interrupted = DeadLetterReplay {
            replayed: 500,
            next: None,
            interrupted: Some(NotifyError::Unavailable),
        };
        let output = retry_outcome(interrupted).unwrap();
        assert!(output.is_failed());
        assert!(output.error().is_some());
        assert_eq!(output.to_json(), json!({ "retried": 500, "next": null }));

        let stopped = DeadLetterReplay {
            replayed: 10_000,
            next: Some(42),
            interrupted: None,
        };
        let output = retry_outcome(stopped).unwrap();
        assert!(!output.is_failed());
        assert_eq!(output.to_json()["next"], json!(42));

        let nothing = DeadLetterReplay {
            interrupted: Some(NotifyError::Unavailable),
            ..DeadLetterReplay::default()
        };
        assert!(retry_outcome(nothing).is_err());
    }
}
