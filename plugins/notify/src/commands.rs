//! 通知投递的运维命令。命令进程不运行 relay 也没有连接，outbox 由服务进程消费。

use crate::store::{ChannelStatus, DeadLetterReplay, NotifyStore, MAX_REPLAY_ROWS};
use crate::NotifyPlugin;
use kxed_core::command::{
    assert_page_limits, empty_page, page_of, Cell, Command, Output, Record, Table,
};
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::DatabaseCapability;
use std::sync::Arc;

kxed_core::command_group!("notify", "Inspect notification delivery");
kxed_core::command_group!("notify dead", "List and requeue notification dead letters");

#[derive(Command)]
#[command(
    name = "notify status",
    plugin = NotifyPlugin,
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
    plugin = NotifyPlugin,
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
    plugin = NotifyPlugin,
    about = "Put the dead letters back into the outbox with their attempts reset; the serving relay delivers them again",
    long_about = "The command handles up to 10000 dead letters per run, and only those that existed when it started. When more remain, the result carries `next` and --after <next> continues from it. A storage failure part-way prints the number requeued so far and then the error."
)]
struct NotifyDeadRetry {
    #[arg(
        long,
        value_name = "ID",
        help = "The next id printed by the previous run"
    )]
    after: Option<u64>,
}

impl Command for NotifyDeadRetry {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let replay = store(ctx)?
            .replay_dead_letters(self.after, MAX_REPLAY_ROWS)
            .await;
        retry_outcome(replay)
    }
}

/// 重放过的死信已经回到 outbox：被存储错误打断时先给出已重放的条数，再按那个错误退出；一条都没重放时直接报错。
fn retry_outcome(replay: DeadLetterReplay) -> Result<Output, AppErr> {
    let mut record = Record::new()
        .field("replayed", replay.replayed)
        .field("next", Cell::opt(replay.next));
    if replay.next.is_some() {
        record = record.note(format!(
            "stopped after {MAX_REPLAY_ROWS} dead letters; pass next to --after to continue"
        ));
    }
    match replay.error {
        Some(error) if replay.replayed == 0 => Err(error.into()),
        Some(error) => Ok(Output::from(record).interrupted(error)),
        None => Ok(record.into()),
    }
}

/// 三张表都在 `SeaOrmPlugin` 的库里：内存库上命令进程读到的是自己的空表。
fn store(ctx: &AppCtx) -> Result<Arc<NotifyStore>, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    ctx.require_state::<NotifyStore>()
}

#[cfg(test)]
mod tests {
    use super::{retry_outcome, DeadLetterReplay};
    use crate::NotifyError;
    use serde_json::json;

    /// 中途的存储错误不丢掉已提交的部分：结果照常给出并带着那个错误；一条都没重放时只有错误。
    #[test]
    fn an_interrupted_retry_reports_what_it_requeued_before_the_error() {
        let interrupted = DeadLetterReplay {
            replayed: 500,
            next: None,
            error: Some(NotifyError::Unavailable),
        };
        let output = retry_outcome(interrupted).unwrap();
        assert!(output.is_failed());
        assert!(output.error().is_some());
        assert_eq!(output.to_json(), json!({ "replayed": 500, "next": null }));

        let stopped = DeadLetterReplay {
            replayed: 10_000,
            next: Some(42),
            error: None,
        };
        let output = retry_outcome(stopped).unwrap();
        assert!(!output.is_failed());
        assert_eq!(output.to_json()["next"], json!(42));

        let nothing = DeadLetterReplay {
            error: Some(NotifyError::Unavailable),
            ..DeadLetterReplay::default()
        };
        assert!(retry_outcome(nothing).is_err());
    }
}
