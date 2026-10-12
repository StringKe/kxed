//! 运维命令的进程级行为：命令进程不自动迁移，没有终端时密码与 TOTP 密钥从 stdin 读、破坏性命令要带 `--force`，
//! 内存库上的命令被拒绝。用真实进程验证，stdin、确认规则与退出码都是进程级的行为。

use kxed::serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SECRET: &str = "JBSWY3DPEHPK3PXP";
const PASSWORD: &str = "erin-opens-an-account";
const SEED_PASSWORD: (&str, &str) = ("KXED__FLY_TENANT__SEED_PASSWORD", "correct-horse-battery");

/// 种子密码只有 `seed` 用：其余命令在没有它的环境里运行，继承来的同名变量先清掉。
fn app(directory: &Path, args: &[&str], stdin: &str) -> Output {
    spawn(directory, args, stdin, &[])
}

fn spawn(directory: &Path, args: &[&str], stdin: &str, extra: &[(&str, &str)]) -> Output {
    let sqlite = |name: &str| format!("sqlite://{}/{name}?mode=rwc", directory.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_kxed-fly-tenant"))
        .args(args)
        .current_dir(directory)
        .env("KXED__DATABASE__URL", sqlite("fly.sqlite"))
        .env("KXED__TASKS__STORAGE__URL", sqlite("tasks.sqlite"))
        .env("KXED__FLY_TENANT__TOTP_KEY", TOTP_KEY)
        .env_remove(SEED_PASSWORD.0)
        .envs(extra.iter().copied())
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
    let seed = ["seed", "--json"];
    let seeded = json(&spawn(directory.path(), &seed, "", &[SEED_PASSWORD]));
    assert_eq!(seeded["accounts"], 4, "{seeded}");
    directory
}

/// 没有种子密码时只有 `seed` 按用法错误拒绝，什么也不写；其余用例里的命令都在没有它的环境里运行。
#[test]
fn only_seed_needs_the_seed_password() {
    let directory = tempfile::tempdir().expect("tempdir");
    refused(&app(directory.path(), &["seed"], ""), 64, "seed_password");
    let pending = statuses(directory.path());
    assert!(
        pending.iter().all(|status| status == "pending"),
        "{pending:?}"
    );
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
        run(&["fly", "member", verb, "erin", tenant, role, "--json"], "")
    };
    let added = json(&member("add", "initech", "admin"));
    assert_eq!(added["user"], erin["user"], "{added}");
    assert_eq!(added["role"], "admin", "{added}");
    assert_eq!(added["changed"], true, "{added}");
    assert_eq!(json(&member("add", "initech", "admin"))["changed"], false);
    // 已有成员保留原角色：请求别的角色不报成功，报错给出改角色的命令。
    let differs = member("add", "initech", "member");
    refused(&differs, 1, "fly member role erin initech member");
    assert!(differs.stdout.is_empty(), "{}", text(&differs.stdout));
    let show = ["fly", "member", "show", "erin", "initech", "--json"];
    assert_eq!(json(&run(&show, ""))["role"], "admin");
    let changed = json(&member("role", "initech", "member"));
    assert_eq!(changed["role"], "member", "{changed}");
    assert_eq!(changed["changed"], true, "{changed}");
    assert_eq!(json(&run(&show, ""))["role"], "member");
    refused(&member("role", "globex", "admin"), 1, "not a member");
    // 拼错的租户 id 不留下成员关系。
    let missing = "tenant initechh does not exist";
    refused(&member("add", "initechh", "admin"), 1, missing);
    refused(
        &run(&["fly", "member", "add", "nobody", "initech", "admin"], ""),
        1,
        "nobody",
    );
}

/// 重置是破坏性命令：没有终端时新密码占用 stdin，无处确认，要带 `--force`。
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
    refused(&run(&reset, "short\n"), 1, "at least 12 characters");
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

/// 按用户名查到的 `user` 就是 `auth sessions`、`auth revoke` 要的 subject；列表按 id 分页，还有下一页时 `next` 是续接的 id。
#[test]
fn accounts_are_shown_and_listed() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    let alice = json(&run(&["fly", "user", "show", "alice", "--json"]));
    assert!(alice["user"].is_i64(), "{alice}");
    assert_eq!(alice["disabled"], false, "{alice}");
    assert_eq!(alice["totp"], false, "{alice}");
    let dave = json(&run(&["fly", "user", "show", "dave", "--json"]));
    assert_eq!(dave["totp"], true, "{dave}");
    refused(&run(&["fly", "user", "show", "nobody"]), 1, "nobody");

    let all = json(&run(&["fly", "user", "list", "--json"]));
    let names = |listed: &Value| -> Vec<String> {
        let rows = listed["items"].as_array().expect("one row per account");
        rows.iter()
            .map(|row| row["username"].as_str().expect("username").to_owned())
            .collect()
    };
    assert_eq!(names(&all), ["alice", "bob", "carol", "dave"]);
    assert!(all["next"].is_null(), "{all}");
    let after = alice["user"].to_string();
    let page = json(&run(&[
        "fly", "user", "list", "--after", &after, "--limit", "2", "--json",
    ]));
    assert_eq!(names(&page), ["bob", "carol"]);
    let next = page["next"].as_str().expect("a following page").to_owned();
    assert_eq!(page["items"][1]["user"].to_string(), next, "{page}");
    let last = json(&run(&["fly", "user", "list", "--after", &next, "--json"]));
    assert_eq!(names(&last), ["dave"]);
    assert!(last["next"].is_null(), "{last}");
}

/// 停用是破坏性命令，启用不是；两者都只改登录资格，成员关系保留。
#[test]
fn an_account_is_disabled_and_enabled_again() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    refused(&run(&["fly", "user", "disable", "bob"]), 64, "--force");
    let disabled = json(&run(&[
        "fly", "user", "disable", "bob", "--force", "--json",
    ]));
    assert_eq!(disabled["disabled"], true, "{disabled}");
    let shown = json(&run(&["fly", "user", "show", "bob", "--json"]));
    assert_eq!(shown["disabled"], true, "{shown}");
    let member = json(&run(&["fly", "member", "show", "bob", "acme", "--json"]));
    assert_eq!(member["role"], "member", "{member}");

    let enabled = json(&run(&["fly", "user", "enable", "bob", "--json"]));
    assert_eq!(enabled["disabled"], false, "{enabled}");
    refused(&run(&["fly", "user", "enable", "nobody"]), 1, "nobody");
}

/// 丢了验证器与恢复码的账户由管理员清除第二因素，清除要确认。
#[test]
fn a_lost_second_factor_is_cleared_with_force() {
    let directory = seeded();
    let run = |args: &[&str]| app(directory.path(), args, "");
    refused(&run(&["fly", "totp", "reset", "dave"]), 64, "--force");
    let shown = json(&run(&["fly", "user", "show", "dave", "--json"]));
    assert_eq!(shown["totp"], true, "{shown}");
    let reset = json(&run(&["fly", "totp", "reset", "dave", "--force", "--json"]));
    assert_eq!(reset["reset"], true, "{reset}");
    let shown = json(&run(&["fly", "user", "show", "dave", "--json"]));
    assert_eq!(shown["totp"], false, "{shown}");
}

/// 内存库只在命令进程自己这里：迁移、开户与播种都以 69 拒绝，不在随进程消失的库上报成功。
#[test]
fn an_in_memory_database_refuses_migrate_fly_and_seed() {
    let directory = tempfile::tempdir().expect("tempdir");
    let memory = ("KXED__DATABASE__URL", "sqlite::memory:");
    let password = format!("{PASSWORD}\n");
    for (args, stdin) in [
        (&["migrate", "up"][..], ""),
        (&["migrate", "status"][..], ""),
        (&["fly", "tenant", "create", "initech", "Initech"][..], ""),
        (&["fly", "user", "create", "erin"][..], password.as_str()),
    ] {
        let output = spawn(directory.path(), args, stdin, &[memory]);
        refused(&output, 69, "process-local");
    }
    let seed = spawn(directory.path(), &["seed"], "", &[memory, SEED_PASSWORD]);
    refused(&seed, 69, "process-local");
}
