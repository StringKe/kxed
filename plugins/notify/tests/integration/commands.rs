//! 运维命令：`notify status` 看积压与死信，`notify dead list` 按 id 分页，`notify dead retry` 按 id 或 `--all` 放回 outbox，
//! `notify dead purge` 删除死信；`notify recipient update` 见 `recipients` 模块。

use crate::support::{manual, manual_with, serving, FakePush, Paid, Reply};
use kxed_core::command::{command_registrations, Output, ParsedArgs};
use kxed_core::{AppCtx, AppErr, Reject, StatusCode};
use kxed_plugin_notify::{NotifyRelay, NotifyStore};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

pub async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

pub fn args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(name, value) in pairs {
        args.push(name, value);
    }
    args
}

async fn status(ctx: &AppCtx) -> Value {
    let output = run(ctx, &["notify", "status"], &ParsedArgs::new()).await;
    output.unwrap().to_json()
}

#[tokio::test]
async fn status_lists_dead_letters_in_pages_and_retry_requeues_them() {
    let db = crate::support::sqlite();
    let push = FakePush::new();
    push.always(Reply::Reject(Reject::Encode));
    let mut running = manual(&db.url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let to = crate::support::user("42");

    assert_eq!(
        status(&ctx).await,
        json!([{ "channel": "push", "pending": 0, "oldest_pending": null, "dead_letters": 0 }])
    );
    let mut sent = Vec::new();
    for invoice in 1..=3 {
        sent.push(store.notify(&to, Paid::push(invoice)).await.unwrap().id);
    }
    assert_eq!(status(&ctx).await[0]["pending"], json!(3));
    let round = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(round.dead_lettered, 3);
    let after_round = status(&ctx).await;
    assert_eq!(
        (&after_round[0]["pending"], &after_round[0]["dead_letters"]),
        (&json!(0), &json!(3))
    );

    let list = ["notify", "dead", "list"];
    let first = run(&ctx, &list, &args(&[("limit", "2")])).await.unwrap();
    let first = first.to_json();
    let rows = first["items"].as_array().expect("one row per dead letter");
    assert_eq!(rows.len(), 2, "{first}");
    assert_eq!(rows[0]["notification"], json!(sent[0]));
    assert_eq!(
        (&rows[0]["channel"], &rows[0]["recipient"], &rows[0]["name"]),
        (
            &json!("push"),
            &json!("identity:user:42"),
            &json!("invoice_paid")
        )
    );
    assert_eq!(rows[0]["attempts"], json!(1));
    let next = first["next"].as_str().expect("a following page").to_owned();
    assert_eq!(rows[1]["id"].to_string(), next, "{first}");
    let paged = args(&[("limit", "2"), ("after", next.as_str())]);
    let last = run(&ctx, &list, &paged).await.unwrap().to_json();
    assert_eq!(last["items"].as_array().unwrap().len(), 1, "{last}");
    assert_eq!(last["items"][0]["notification"], json!(sent[2]));
    assert!(last["next"].is_null(), "{last}");
    let other = args(&[("limit", "2"), ("channel", "sms")]);
    let none = run(&ctx, &list, &other).await.unwrap().to_json();
    assert_eq!(none, json!({ "items": [], "next": null }));

    let retry = ["notify", "dead", "retry"];
    let mut chosen = ParsedArgs::new();
    chosen.push("ids", next.as_str()).push("ids", "999999");
    let one = run(&ctx, &retry, &chosen).await.unwrap();
    assert_eq!(one.to_json(), json!({ "retried": 1, "next": null }));
    let mut other = args(&[("channel", "sms")]);
    other.set_flag("all");
    let none = run(&ctx, &retry, &other).await.unwrap();
    assert_eq!(none.to_json(), json!({ "retried": 0, "next": null }));
    let mut every = ParsedArgs::new();
    every.set_flag("all");
    let retried = run(&ctx, &retry, &every).await.unwrap();
    assert!(!retried.is_failed());
    assert_eq!(retried.to_json(), json!({ "retried": 2, "next": null }));
    let emptied = run(&ctx, &list, &args(&[("limit", "2")])).await.unwrap();
    assert_eq!(emptied.to_json(), json!({ "items": [], "next": null }));
    let requeued = status(&ctx).await;
    assert_eq!(
        (&requeued[0]["pending"], &requeued[0]["dead_letters"]),
        (&json!(3), &json!(0))
    );
    running.shutdown().await.unwrap();
}

/// 按 id 删除只删指定的死信；`--all --channel` 只删这个通道的；到期删除只删移入时刻早于界限的行。
#[tokio::test]
async fn purge_deletes_dead_letters_by_id_or_all_and_expired_ones_are_pruned() {
    let db = crate::support::sqlite();
    let push = FakePush::new();
    push.always(Reply::Reject(Reject::Encode));
    let mut running = manual(&db.url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let to = crate::support::user("42");
    for invoice in 1..=4 {
        store.notify(&to, Paid::push(invoice)).await.unwrap();
    }
    let round = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(round.dead_lettered, 4);
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    let ids: Vec<String> = letters.iter().map(|letter| letter.id.to_string()).collect();

    let purge = ["notify", "dead", "purge"];
    let mut chosen = ParsedArgs::new();
    chosen.push("ids", ids[0].as_str()).push("ids", "999999");
    let purged = run(&ctx, &purge, &chosen).await.unwrap();
    assert_eq!(purged.to_json(), json!({ "purged": 1, "more": false }));
    assert_eq!(status(&ctx).await[0]["dead_letters"], json!(3));

    let mut other = args(&[("channel", "sms")]);
    other.set_flag("all");
    let none = run(&ctx, &purge, &other).await.unwrap();
    assert_eq!(none.to_json(), json!({ "purged": 0, "more": false }));

    let past = SystemTime::UNIX_EPOCH;
    assert_eq!(store.prune_dead_letters(past, 256).await.unwrap(), 0);
    let future = SystemTime::now() + Duration::from_secs(1);
    assert_eq!(store.prune_dead_letters(future, 1).await.unwrap(), 1);
    assert_eq!(status(&ctx).await[0]["dead_letters"], json!(2));

    let mut all = args(&[("channel", "push")]);
    all.set_flag("all");
    let purged = run(&ctx, &purge, &all).await.unwrap();
    assert_eq!(purged.to_json(), json!({ "purged": 2, "more": false }));
    assert_eq!(status(&ctx).await[0]["dead_letters"], json!(0));
    running.shutdown().await.unwrap();
}

/// 内存库上命令进程读到的是自己的空表：命令以 503 拒绝，不报「没有积压」。
#[tokio::test]
async fn an_in_memory_database_refuses_the_notify_commands() {
    let harness = serving("sqlite::memory:", &FakePush::new());
    let mut running = manual_with(harness).await;
    let paths: [(&[&str], ParsedArgs); 5] = [
        (&["notify", "status"], ParsedArgs::new()),
        (&["notify", "dead", "list"], args(&[("limit", "2")])),
        (&["notify", "dead", "retry"], args(&[("ids", "1")])),
        (&["notify", "dead", "purge"], args(&[("ids", "1")])),
        (
            &["notify", "recipient", "update"],
            args(&[("guard", "user")]),
        ),
    ];
    for (path, parsed) in paths {
        let error = run(running.app(), path, &parsed)
            .await
            .expect_err("a process-local database is refused");
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
    }
    running.shutdown().await.unwrap();
}
