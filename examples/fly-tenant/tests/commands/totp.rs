//! TOTP 的迁入与清除：两条都替换或移除两步验证，是破坏性命令。没有终端时密钥占用 stdin，无处确认，要带 `--force`。

use super::{app, json, refused, seeded, text};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[test]
fn a_piped_secret_is_imported_with_force() {
    let directory = seeded();
    let run = |args: &[&str], stdin: &str| app(directory.path(), args, stdin);
    let secret = format!("{SECRET}\n");
    refused(
        &run(&["fly", "totp", "import", "alice"], &secret),
        64,
        "--force",
    );
    let show = ["fly", "user", "show", "alice", "--json"];
    assert_eq!(json(&run(&show, ""))["totp"], false);

    let import = ["fly", "totp", "import", "alice", "--force", "--json"];
    let imported = run(&import, &secret);
    let result = json(&imported);
    assert_eq!(result["imported"], true, "{result}");
    assert!(result["user"].is_i64(), "{result}");
    assert!(!text(&imported.stderr).contains(SECRET));
    assert_eq!(json(&run(&show, ""))["totp"], true);

    let unknown = run(&["fly", "totp", "import", "nobody", "--force"], &secret);
    refused(&unknown, 1, "nobody");
}

#[test]
fn a_missing_or_malformed_secret_is_a_usage_error() {
    let directory = seeded();
    let import = ["fly", "totp", "import", "alice", "--force"];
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

/// 丢了验证器与恢复码的账户由管理员清除两步验证，清除要确认。
#[test]
fn a_lost_two_factor_is_reset_with_force() {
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
