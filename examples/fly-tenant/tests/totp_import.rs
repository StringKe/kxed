//! `fly totp import` 的密钥只从管道读：不带 `--force` 就能执行，没有输入或输入不是 base32 时以用法错误结束。
//! 用真实进程验证，stdin 与确认规则都是进程级的行为。

use kxed::serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SECRET: &str = "JBSWY3DPEHPK3PXP";

fn fly(directory: &Path, args: &[&str], stdin: &str) -> Output {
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

#[test]
fn a_piped_secret_is_imported_without_force() {
    let directory = tempfile::tempdir().expect("tempdir");
    let imported = fly(
        directory.path(),
        &["fly", "totp", "import", "alice", "--json"],
        &format!("{SECRET}\n"),
    );
    let stderr = text(&imported.stderr);
    assert_eq!(imported.status.code(), Some(0), "{stderr}");
    let result: Value = kxed::serde_json::from_slice(&imported.stdout).expect("one JSON document");
    assert_eq!(result["imported"], true, "{result}");
    assert!(result["user"].is_i64(), "{result}");
    assert!(!stderr.contains(SECRET), "{stderr}");

    let unknown = fly(
        directory.path(),
        &["fly", "totp", "import", "nobody"],
        &format!("{SECRET}\n"),
    );
    assert_eq!(unknown.status.code(), Some(1), "{}", text(&unknown.stderr));
    assert!(text(&unknown.stderr).contains("nobody"));
}

#[test]
fn a_missing_or_malformed_secret_is_a_usage_error() {
    let directory = tempfile::tempdir().expect("tempdir");
    let empty = fly(directory.path(), &["fly", "totp", "import", "alice"], "");
    assert_eq!(empty.status.code(), Some(64), "{}", text(&empty.stderr));
    assert!(
        text(&empty.stderr).contains("pipe the base32 TOTP secret"),
        "{}",
        text(&empty.stderr)
    );

    let malformed = fly(
        directory.path(),
        &["fly", "totp", "import", "alice"],
        "not base32!\n",
    );
    assert_eq!(
        malformed.status.code(),
        Some(64),
        "{}",
        text(&malformed.stderr)
    );
    assert!(text(&malformed.stderr).contains("base32"));
}

/// 移出成员仍是破坏性命令：没有终端时不带 `--force` 不执行。
#[test]
fn removing_a_member_still_needs_force_without_a_terminal() {
    let directory = tempfile::tempdir().expect("tempdir");
    let refused = fly(
        directory.path(),
        &["fly", "member", "remove", "bob", "acme"],
        "",
    );
    assert_eq!(refused.status.code(), Some(64), "{}", text(&refused.stderr));
    assert!(text(&refused.stderr).contains("--force"));
    let shown = fly(
        directory.path(),
        &["fly", "member", "show", "bob", "acme", "--json"],
        "",
    );
    assert_eq!(shown.status.code(), Some(0), "{}", text(&shown.stderr));
    let removed = fly(
        directory.path(),
        &[
            "fly", "member", "remove", "bob", "acme", "--force", "--json",
        ],
        "",
    );
    assert_eq!(removed.status.code(), Some(0), "{}", text(&removed.stderr));
    let result: Value = kxed::serde_json::from_slice(&removed.stdout).expect("one JSON document");
    assert_eq!(result["removed"], true, "{result}");
}
