//! `migrate down`：示例的订单与订单明细迁移、settings 迁移、Fly 的四条账户迁移与排在最前的 notify 迁移都实现了 `down`，从最近执行的开始按逆序回滚。

use super::{app, json, refused, seeded, statuses, text};
use kxed::plugins::notify::NotifyStore;
use kxed::plugins::seaorm::audit;
use kxed::plugins::seaorm::sea_orm_migration::MigrationTrait;
use kxed::plugins::settings::SettingsPlugin;
use kxed::serde_json::Value;

const ORDER_LINES: &str = "m20261022_000001_order_lines";
const ORDERS: &str = "m20261005_000001_orders";
const ACCOUNT_TABLES: &str = "m20261221_000001_identity_schema_tenant_account";
const SESSION_COMMENTS: &str = "m20261221_000002_kxed_session_comments";
const SESSION_TABLES: &str = "m20261221_000001_kxed_session_tables";
const OWN: usize = 3;

fn migrations(listed: &Value) -> Vec<String> {
    let rows = listed.as_array().expect("one row per migration");
    rows.iter()
        .map(|row| row["migration"].as_str().expect("migration").to_owned())
        .collect()
}

/// plugin 自带的迁移最近执行的在前，与 `migrate down` 的回滚顺序一致。
fn newest_first(migrations: Vec<Box<dyn MigrationTrait>>) -> Vec<String> {
    let names = migrations
        .iter()
        .map(|migration| migration.name().to_owned());
    names.rev().collect()
}

#[test]
fn migrations_roll_back_newest_first_and_apply_again() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    let notify = newest_first(NotifyStore::migrations());
    let settings = newest_first(SettingsPlugin::migrations());
    let session = [SESSION_COMMENTS.to_owned(), SESSION_TABLES.to_owned()];
    // 被拒提交写的审计表由 Fly 账户 plugin 自带迁移（优先级 10，最先建、最后删），Migrator 里没有。
    let audit = newest_first(audit::history_migrations());
    let total = OWN + notify.len() + session.len() + settings.len() + audit.len();
    // 回滚是破坏性命令：没有终端时不带 --force 不执行。
    refused(&run(&["migrate", "down"]), 64, "--force");
    let applied = statuses(directory.path());
    assert_eq!(applied, vec!["applied"; total]);

    // 最近执行的是订单明细与订单表：回滚两步只删它们，明细表引用订单表所以先删，账户表与账户都在。
    let two = json(&run(&[
        "migrate", "down", "--steps", "2", "--force", "--json",
    ]));
    assert_eq!(migrations(&two), [ORDER_LINES, ORDERS]);
    let mut after_two = vec!["applied"; total - 2];
    after_two.extend(["pending"; 2]);
    assert_eq!(statuses(directory.path()), after_two);
    json(&run(&["fly", "user", "show", "alice", "--json"]));

    // 其余按逆序回滚：先删设置表与 notify 表（插件优先级 50 按 owner 逆序），再删两批索引、用户名规整与五张账户表（优先级 20）。
    let steps = total.to_string();
    let down = [
        "migrate",
        "down",
        "--steps",
        steps.as_str(),
        "--force",
        "--json",
    ];
    let rest = json(&run(&down));
    let mut expected = settings;
    expected.extend(session);
    expected.extend(notify);
    expected.push(ACCOUNT_TABLES.to_owned());
    expected.extend(audit);
    assert_eq!(migrations(&rest), expected);
    let after_all = statuses(directory.path());
    assert_eq!(after_all, vec!["pending"; total]);
    let show = run(&["fly", "user", "show", "alice"]);
    assert_eq!(show.status.code(), Some(69), "{}", text(&show.stderr));
    // 没有可回滚的迁移时以 0 结束，结果为空。
    assert!(migrations(&json(&run(&down))).is_empty());

    // 表随回滚删除，再迁移得到的是空表：之前的账户不在了。
    json(&run(&["migrate", "up", "--json"]));
    let again = statuses(directory.path());
    assert_eq!(again, vec!["applied"; total]);
    refused(&run(&["fly", "user", "show", "alice"]), 1, "alice");
}
