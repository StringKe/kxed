//! 运维命令路径是 `<域> [<子对象>] <动作>`：末段是动词表里的动作，名词动作只有 `status`、`stat` 与 `password`；单段路径只留给框架内建命令；
//! 末段是删除、清空或撤销类动词的命令必须标 `destructive`。命令清单与 `command_names` 收集的相同。

use std::collections::{BTreeMap, BTreeSet};

/// 运维命令末段允许的动作。`password` 表示设置密码。
pub const VERBS: &[&str] = &[
    "add", "cancel", "check", "create", "delete", "describe", "disable", "down", "enable", "fresh",
    "import", "issue", "list", "password", "pause", "plan", "prune", "purge", "refresh", "rekey",
    "remove", "reset", "restart", "resume", "retry", "revoke", "run", "seed", "show", "start",
    "stat", "status", "stop", "touch", "up", "update",
];
/// `rpc` 域的客户端生成命令以目标语言结尾，`rpc ts` 读作「生成 TS 客户端」。
pub const RPC_TARGETS: &[&str] = &["ts", "java", "php"];
/// `probe` 域的健康探针命令以目标探针结尾：`probe ready`、 `probe live`。
pub const PROBE_TARGETS: &[&str] = &["ready", "live"];
/// 只有框架内建命令可以只有一段。
pub const SINGLE: &[&str] = &[
    "serve",
    "help",
    "about",
    "routes",
    "doctor",
    "drain",
    "down",
    "up",
    "stat",
    "setup",
    "install",
    "uninstall",
];
/// 执行后无法撤回的动作，确认提示靠 `destructive` 标记。
pub const DESTRUCTIVE: &[&str] = &["delete", "purge", "revoke", "reset", "fresh", "refresh"];

/// `shipped` 是编进 binary 的命令（值为是否 destructive），`samples` 是示例应用声明的命令。
pub fn check(shipped: &BTreeMap<String, bool>, samples: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let all = shipped
        .iter()
        .map(|(path, destructive)| (path, Some(*destructive)));
    for (path, destructive) in all.chain(samples.iter().map(|path| (path, None))) {
        let segments: Vec<&str> = path.split(' ').collect();
        let last = segments.last().copied().unwrap_or_default();
        if segments.len() == 1 {
            if !SINGLE.contains(&last) {
                failures.push(format!("command `{path}` has a single segment; application commands are `<domain> <action>`, single segments are reserved for {}", SINGLE.join(", ")));
            }
            continue;
        }
        let generator = (segments[0] == "rpc" && RPC_TARGETS.contains(&last))
            || (segments[0] == "probe" && PROBE_TARGETS.contains(&last))
            || segments == ["vite", "plugin"];
        if !VERBS.contains(&last) && !generator {
            failures.push(format!("command `{path}` ends with `{last}`, which is not an action; end it with one of {} (docs/maintainers/NAMING.md section 8)", VERBS.join(", ")));
        }
        if DESTRUCTIVE.contains(&last) && destructive == Some(false) {
            failures.push(format!("command `{path}` ends with `{last}` but is not marked destructive; add `destructive` to its #[command(..)]"));
        }
    }
    failures
}
