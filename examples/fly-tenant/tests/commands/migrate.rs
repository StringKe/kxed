//! `migrate down`：示例的订单与订单明细迁移和 Fly 的五条账户迁移都实现了 `down`，从最近执行的开始按逆序回滚。

use super::{app, json, refused, seeded, statuses, text};
use kxed::serde_json::Value;

const ORDER_LINES: &str = "m20261022_000001_order_lines";
const ORDERS: &str = "m20261005_000001_orders";
const LOOKUPS: &str = "m20261019_000002_fly_lookup_indexes";
const INDEXES: &str = "m20261019_000001_fly_account_indexes";
const USERNAMES: &str = "m20261015_000001_fly_usernames";
const DISABLED_COLUMN: &str = "m20261012_000001_fly_users_disabled";
const ACCOUNT_TABLES: &str = "m20261011_000001_fly_account_tables";

fn migrations(listed: &Value) -> Vec<String> {
    let rows = listed.as_array().expect("one row per migration");
    rows.iter()
        .map(|row| row["migration"].as_str().expect("migration").to_owned())
        .collect()
}

#[test]
fn migrations_roll_back_newest_first_and_apply_again() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    // 回滚是破坏性命令：没有终端时不带 --force 不执行。
    refused(&run(&["migrate", "down"]), 64, "--force");
    let applied = statuses(directory.path());
    assert_eq!(applied, ["applied"; 7]);

    // 最近执行的是订单明细与订单表：回滚两步只删它们，明细表引用订单表所以先删，账户表与账户都在。
    let two = json(&run(&[
        "migrate", "down", "--steps", "2", "--force", "--json",
    ]));
    assert_eq!(migrations(&two), [ORDER_LINES, ORDERS]);
    let after_two = statuses(directory.path());
    assert_eq!(
        after_two,
        ["applied", "applied", "applied", "applied", "applied", "pending", "pending"]
    );
    json(&run(&["fly", "user", "show", "alice", "--json"]));

    // 其余五条按逆序回滚：先删两批索引，用户名规整不改动，再删 `disabled` 列，最后删五张账户表。
    let down = ["migrate", "down", "--steps", "7", "--force", "--json"];
    let rest = json(&run(&down));
    assert_eq!(
        migrations(&rest),
        [LOOKUPS, INDEXES, USERNAMES, DISABLED_COLUMN, ACCOUNT_TABLES]
    );
    let after_all = statuses(directory.path());
    assert_eq!(after_all, ["pending"; 7]);
    let show = run(&["fly", "user", "show", "alice"]);
    assert_eq!(show.status.code(), Some(69), "{}", text(&show.stderr));
    // 没有可回滚的迁移时以 0 结束，结果为空。
    assert!(migrations(&json(&run(&down))).is_empty());

    // 表随回滚删除，再迁移得到的是空表：之前的账户不在了。
    json(&run(&["migrate", "up", "--json"]));
    let again = statuses(directory.path());
    assert_eq!(again, ["applied"; 7]);
    refused(&run(&["fly", "user", "show", "alice"]), 1, "alice");
}
