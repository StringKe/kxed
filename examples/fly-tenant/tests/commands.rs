//! 运维命令的进程级行为：命令进程不自动迁移，密码与 TOTP 密钥只从 stdin 读，破坏性命令没有终端时要带 `--force`。
//! 用真实进程验证，stdin、确认规则与退出码都是进程级的行为。

use kxed::serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SECRET: &str = "JBSWY3DPEHPK3PXP";
const PASSWORD: &str = "erin-opens-an-account";

fn app(directory: &Path, args: &[&str], stdin: &str) -> Output {
    let sqlite = |name: &str| format!("sqlite://{}/{name}?mode=rwc", directory.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_kxed-fly-tenant"))
        .args(args)
        .current_dir(directory)
        .env("KXED__DATABASE__URL", sqlite("fly.sqlite"))
        .env("KXED__TASKS__STORAGE__URL", sqlite("tasks.sqlite"))
        .env("KXED__FLY_TENANT__TOTP_KEY", TOTP_KEY)
        .env("KXED__FLY_TENANT__SEED_PASSWORD", "correct-horse-battery")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn kxed-fly-tenant");
    let mut pipe = child.stdin.take().expect("piped stdin");
    pipe.write_all(stdin.as_bytes()).expect("write stdin");
    drop(pipe);
    child.wait_with_output().expect("the command exits")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// 带 `--json` 的命令成功时 stdout 是一份 JSON 文档。
fn json(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    kxed::serde_json::from_slice(&output.stdout).expect("one JSON document")
}

fn refused(output: &Output, code: i32, message: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

fn migrated() -> TempDir {
    let directory = tempfile::tempdir().expect("tempdir");
    json(&app(directory.path(), &["migrate", "up", "--json"], ""));
    directory
}

/// 演示租户与四个账户；`seed` 自己先迁移。
fn seeded() -> TempDir {
    let directory = tempfile::tempdir().expect("tempdir");
    let seeded = json(&app(directory.path(), &["seed", "--json"], ""));
    assert_eq!(seeded["accounts"], 4, "{seeded}");
    directory
}

fn statuses(directory: &Path) -> Vec<String> {
    let listed = json(&app(directory, &["migrate", "status", "--json"], ""));
    let rows = listed.as_array().expect("one row per migration");
    assert!(!rows.is_empty(), "{listed}");
    rows.iter()
        .map(|row| row["status"].as_str().expect("status").to_owned())
        .collect()
}

/// 新库上的账户命令读不到表，按服务不可用结束，没有顺带迁移；`migrate up` 之后同一条命令读到库。
#[test]
fn a_command_process_does_not_migrate_until_asked() {
    let directory = tempfile::tempdir().expect("tempdir");
    let show = ["fly", "member", "show", "bob", "acme"];
    let unavailable = app(directory.path(), &show, "");
    assert_eq!(
        unavailable.status.code(),
        Some(69),
        "{}",
        text(&unavailable.stderr)
    );
    let pending = statuses(directory.path());
    assert!(
        pending.iter().all(|status| status == "pending"),
        "{pending:?}"
    );

    json(&app(directory.path(), &["migrate", "up", "--json"], ""));
    let applied = statuses(directory.path());
    assert!(
        applied.iter().all(|status| status == "applied"),
        "{applied:?}"
    );
    refused(&app(directory.path(), &show, ""), 1, "bob");
}

#[test]
fn a_tenant_an_account_and_its_membership_are_created_from_the_command_line() {
    let directory = migrated();
    let run = |args: &[&str], stdin: &str| app(directory.path(), args, stdin);
    let tenant = json(&run(
        &["fly", "tenant", "create", "initech", "Initech", "--json"],
        "",
    ));
    assert_eq!(tenant["tenant"], "initech", "{tenant}");
    json(&run(
        &["fly", "tenant", "create", "initech", "Renamed", "--json"],
        "",
    ));

    let create = ["fly", "user", "create", "erin", "--json"];
    refused(&run(&create, ""), 64, "pipe the password");
    refused(&run(&create, "short\n"), 1, "length rules");
    let created = run(&create, &format!("{PASSWORD}\n"));
    let erin = json(&created);
    assert!(erin["user"].is_i64(), "{erin}");
    assert_eq!(erin["username"], "erin", "{erin}");
    assert!(!text(&created.stderr).contains(PASSWORD));
    refused(&run(&create, &format!("{PASSWORD}\n")), 1, "already taken");

    let added = json(&run(
        &["fly", "member", "add", "erin", "initech", "admin", "--json"],
        "",
    ));
    assert_eq!(added["user"], erin["user"], "{added}");
    // 已有成员保留原角色。
    json(&run(
        &[
            "fly", "member", "add", "erin", "initech", "member", "--json",
        ],
        "",
    ));
    let shown = json(&run(
        &["fly", "member", "show", "erin", "initech", "--json"],
        "",
    ));
    assert_eq!(shown["role"], "admin", "{shown}");
    refused(
        &run(&["fly", "member", "add", "nobody", "initech", "admin"], ""),
        1,
        "nobody",
    );
}

/// 重置是破坏性命令，新密码又只能经 stdin 传入，所以总要带 `--force`。
#[test]
fn an_administrator_resets_a_password_from_stdin() {
    let directory = seeded();
    let run = |args: &[&str], stdin: &str| app(directory.path(), args, stdin);
    let reset = ["fly", "user", "password", "bob", "--force", "--json"];
    refused(
        &run(
            &["fly", "user", "password", "bob"],
            &format!("{PASSWORD}\n"),
        ),
        64,
        "--force",
    );
    refused(&run(&reset, ""), 64, "pipe the password");
    refused(&run(&reset, "short\n"), 1, "length rules");
    let done = run(&reset, &format!("{PASSWORD}\n"));
    let result = json(&done);
    assert_eq!(result["reset"], true, "{result}");
    assert!(!text(&done.stderr).contains(PASSWORD));
    refused(
        &run(
            &["fly", "user", "password", "nobody", "--force"],
            &format!("{PASSWORD}\n"),
        ),
        1,
        "nobody",
    );
}

#[test]
fn a_piped_secret_is_imported_without_force() {
    let directory = seeded();
    let imported = app(
        directory.path(),
        &["fly", "totp", "import", "alice", "--json"],
        &format!("{SECRET}\n"),
    );
    let result = json(&imported);
    assert_eq!(result["imported"], true, "{result}");
    assert!(result["user"].is_i64(), "{result}");
    assert!(!text(&imported.stderr).contains(SECRET));

    let unknown = app(
        directory.path(),
        &["fly", "totp", "import", "nobody"],
        &format!("{SECRET}\n"),
    );
    refused(&unknown, 1, "nobody");
}

#[test]
fn a_missing_or_malformed_secret_is_a_usage_error() {
    let directory = seeded();
    let import = ["fly", "totp", "import", "alice"];
    refused(
        &app(directory.path(), &import, ""),
        64,
        "pipe the base32 TOTP secret",
    );
    refused(
        &app(directory.path(), &import, "not base32!\n"),
        64,
        "base32",
    );
}

/// 移出成员仍是破坏性命令：没有终端时不带 `--force` 不执行。
#[test]
fn removing_a_member_still_needs_force_without_a_terminal() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    refused(
        &run(&["fly", "member", "remove", "bob", "acme"]),
        64,
        "--force",
    );
    let shown = json(&run(&["fly", "member", "show", "bob", "acme", "--json"]));
    assert_eq!(shown["role"], "member", "{shown}");
    let removed = json(&run(&[
        "fly", "member", "remove", "bob", "acme", "--force", "--json",
    ]));
    assert_eq!(removed["removed"], true, "{removed}");
}
