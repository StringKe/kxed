//! 挂载、卸载与冻结卷需要 root；CI runner 以普通用户运行但有无密码 sudo，所以非 root 时经 `sudo -n` 执行。

use anyhow::Result;
use std::process::Command;

#[allow(unsafe_code)]
pub fn is_root() -> bool {
    // SAFETY: geteuid 没有前置条件，只读取进程凭据；std 没有对应的安全封装。
    unsafe { libc::geteuid() == 0 }
}

/// root 时直接执行，否则 `sudo -n`：没有无密码 sudo 时立即失败，不停下来等密码。
pub fn command(args: &[&str], root: bool) -> Command {
    let mut command;
    if root {
        command = Command::new(args[0]);
        command.args(&args[1..]);
    } else {
        command = Command::new("sudo");
        command.arg("-n").args(args);
    }
    command
}

pub fn run(args: &[&str]) -> Result<()> {
    super::run(&mut command(args, is_root()))
}

/// 非 root 时探测 `sudo -n true`，能提权才算具备挂载条件。
pub fn available() -> bool {
    is_root()
        || Command::new("sudo")
            .args(["-n", "true"])
            .output()
            .is_ok_and(|output| output.status.success())
}

#[cfg(test)]
mod tests {
    use super::command;

    fn parts(command: &std::process::Command) -> Vec<String> {
        std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|part| part.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn root_runs_the_tool_directly_and_others_go_through_non_interactive_sudo() {
        let args = ["mount", "-o", "loop", "image", "mnt"];
        assert_eq!(
            parts(&command(&args, true)),
            ["mount", "-o", "loop", "image", "mnt"]
        );
        assert_eq!(
            parts(&command(&args, false)),
            ["sudo", "-n", "mount", "-o", "loop", "image", "mnt"]
        );
    }
}
