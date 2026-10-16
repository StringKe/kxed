//! 租户与成员命令：输出写回读到的结果，写错的租户 id 与非成员都以 404 结束（退出码 1），不报成功。

use super::{app, json, migrated, refused, seeded, text, PASSWORD};

#[test]
fn a_tenant_an_account_and_its_membership_are_created_from_the_command_line() {
    let directory = migrated();
    let run = |args: &[&str], stdin: &str| app(directory.path(), args, stdin);
    let create = ["fly", "tenant", "create", "initech", "Initech", "--json"];
    let tenant = json(&run(&create, ""));
    assert_eq!(tenant["tenant"], "initech", "{tenant}");
    assert_eq!(tenant["name"], "Initech", "{tenant}");
    assert_eq!(tenant["changed"], true, "{tenant}");
    assert_eq!(json(&run(&create, ""))["changed"], false);
    // 已有租户保留原名：请求别的名字不报成功，也不输出结果。
    let renamed = run(
        &["fly", "tenant", "create", "initech", "Renamed", "--json"],
        "",
    );
    refused(&renamed, 1, "already exists with the name");
    assert!(renamed.stdout.is_empty(), "{}", text(&renamed.stdout));

    let create = ["fly", "user", "create", "erin", "--json"];
    refused(&run(&create, ""), 64, "pipe the password");
    refused(&run(&create, "short\n"), 1, "at least 12 characters");
    let created = run(&create, &format!("{PASSWORD}\n"));
    let erin = json(&created);
    assert!(erin["user"].is_i64(), "{erin}");
    assert_eq!(erin["username"], "erin", "{erin}");
    assert!(!text(&created.stderr).contains(PASSWORD));
    // 用户名占用在读密码之前就报出，不带密码长度的说法。
    let taken = run(&create, "");
    refused(&taken, 1, "already taken");
    assert!(!text(&taken.stderr).contains("characters"));
    refused(&run(&["fly", "user", "create", "e\trin"], ""), 1, "control");

    let member = |verb: &'static str, tenant: &'static str, role: &'static str| {
        run(
            &[
                "fly", "member", verb, tenant, "erin", "--role", role, "--json",
            ],
            "",
        )
    };
    let added = json(&member("add", "initech", "admin"));
    assert_eq!(added["user"], erin["user"], "{added}");
    assert_eq!(added["role"], "admin", "{added}");
    assert_eq!(added["changed"], true, "{added}");
    assert_eq!(json(&member("add", "initech", "admin"))["changed"], false);
    // 已有成员保留原角色：请求别的角色不报成功，报错给出改角色的命令。
    let differs = member("add", "initech", "member");
    let fix = format!(
        "fly member update initech --id {} --role member",
        erin["user"]
    );
    refused(&differs, 1, &fix);
    assert!(differs.stdout.is_empty(), "{}", text(&differs.stdout));
    let show = ["fly", "member", "show", "initech", "erin", "--json"];
    assert_eq!(json(&run(&show, ""))["role"], "admin");
    let changed = json(&member("update", "initech", "member"));
    assert_eq!(changed["role"], "member", "{changed}");
    assert_eq!(changed["changed"], true, "{changed}");
    assert_eq!(json(&run(&show, ""))["role"], "member");
    // 按位置写角色的旧脚本以 64 结束，角色不变。
    for old in [
        ["fly", "member", "update", "initech", "admin", "erin"],
        ["fly", "member", "update", "initech", "erin", "admin"],
    ] {
        let rejected = run(&old, "");
        assert_eq!(
            rejected.status.code(),
            Some(64),
            "{}",
            text(&rejected.stderr)
        );
    }
    assert_eq!(json(&run(&show, ""))["role"], "member");
    refused(&member("update", "globex", "admin"), 1, "not a member");
    // 拼错的租户 id 不留下成员关系。
    let missing = "tenant initechh does not exist";
    refused(&member("add", "initechh", "admin"), 1, missing);
    refused(
        &run(
            &[
                "fly", "member", "add", "initech", "nobody", "--role", "admin",
            ],
            "",
        ),
        1,
        "nobody",
    );
}

/// 移出成员是破坏性命令：没有终端时不带 `--force` 不执行。写错的租户 id、别的租户与已移出的成员不报 `removed`。
#[test]
fn removing_a_member_needs_force_and_an_actual_membership() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    refused(
        &run(&["fly", "member", "remove", "acme", "bob"]),
        64,
        "--force",
    );
    let show = ["fly", "member", "show", "acme", "bob", "--json"];
    assert_eq!(json(&run(&show))["role"], "member");

    for (tenant, user, message) in [
        ("acmee", "bob", "not a member of tenant acmee"),
        ("globex", "bob", "not a member of tenant globex"),
        ("acme", "nobody", "user nobody does not exist"),
    ] {
        let missed = run(&["fly", "member", "remove", tenant, user, "--force", "--json"]);
        refused(&missed, 1, message);
        assert!(missed.stdout.is_empty(), "{}", text(&missed.stdout));
    }
    assert_eq!(json(&run(&show))["role"], "member");

    let remove = [
        "fly", "member", "remove", "acme", "bob", "--force", "--json",
    ];
    let removed = json(&run(&remove));
    assert_eq!(removed["removed"], true, "{removed}");
    refused(&run(&show), 1, "not a member of tenant acme");
    refused(&run(&remove), 1, "not a member of tenant acme");
}
