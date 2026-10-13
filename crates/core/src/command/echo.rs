//! 终端回显的开关，直接操作进程继承来的 fd。命令经 `systemd-run --pipe` 这类包装执行时进程没有控制终端，
//! `/dev/tty` 打不开，重新打开 `/dev/stdin` 又要求对调用者的终端设备有权限；继承来的 fd 在这两种情况下都可用。
//! 不用 rpassword：它只对自己按路径打开的终端设 termios，读调用方给的 reader 时不关回显。

use nix::sys::termios::{tcgetattr, tcsetattr, LocalFlags, SetArg, Termios};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

/// 存活期间终端不回显输入，回车照常换行；析构时恢复原设置，等待回答的 future 被丢弃（Ctrl-C）时同样恢复。
/// 破坏性命令的 y/N 确认与读密码的命令共用它。
pub struct EchoOff {
    terminal: OwnedFd,
    saved: Termios,
}

impl EchoOff {
    /// 关回显的同时丢弃已到达而未读的输入（`TCSAFLUSH`）：提示出现之前预先键入或粘贴的行可能已被回显，
    /// 不能再被当成回答或密码读走，操作者要在提示之后重新输入。fd 不是终端时返回错误。
    pub fn on(terminal: BorrowedFd<'_>) -> io::Result<Self> {
        let terminal = terminal.try_clone_to_owned()?;
        let saved = tcgetattr(&terminal)?;
        let mut hidden = saved.clone();
        hidden.local_flags.remove(LocalFlags::ECHO);
        hidden.local_flags.insert(LocalFlags::ECHONL);
        tcsetattr(&terminal, SetArg::TCSAFLUSH, &hidden)?;
        Ok(Self { terminal, saved })
    }

    pub fn stdin() -> io::Result<Self> {
        Self::on(io::stdin().as_fd())
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        let _ = tcsetattr(&self.terminal, SetArg::TCSANOW, &self.saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::fcntl::{fcntl, FcntlArg, OFlag};
    use nix::pty::openpty;
    use std::fs::File;
    use std::io::{BufRead, BufReader, Read, Write};

    /// 一对伪终端：前者是操作者一侧（非阻塞，读得到终端回显的内容），后者是命令进程拿到的终端。
    fn pty() -> (File, File) {
        let pty = openpty(None, None).expect("open a pty");
        fcntl(&pty.master, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).expect("non-blocking operator");
        (File::from(pty.master), File::from(pty.slave))
    }

    fn echoes(terminal: &File) -> bool {
        let attributes = tcgetattr(terminal).expect("terminal attributes");
        attributes.local_flags.contains(LocalFlags::ECHO)
    }

    /// 操作者一侧的非阻塞读，直到读到 `needle`。
    fn echoed_until(operator: &mut File, needle: &str) -> String {
        let deadline = std::time::Instant::now() + crate::testing::EVENT_LIMIT;
        let mut echoed = Vec::new();
        loop {
            let _ = operator.read_to_end(&mut echoed);
            let text = String::from_utf8_lossy(&echoed).into_owned();
            if text.contains(needle) {
                return text;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no {needle:?}: {text:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// 守卫存活时敲进去的内容不回显、回车仍换行，读到的行完整；守卫析构后回显恢复。
    #[test]
    fn a_terminal_does_not_echo_a_secret_and_echoes_again_afterwards() {
        let (mut operator, terminal) = pty();
        assert!(echoes(&terminal));
        let hidden = EchoOff::on(terminal.as_fd()).expect("a pty is a terminal");
        assert!(!echoes(&terminal));

        operator.write_all(b"s3cret-pass\n").expect("type a line");
        let mut typed = String::new();
        BufReader::new(&terminal)
            .read_line(&mut typed)
            .expect("read the line");
        assert_eq!(typed, "s3cret-pass\n");
        // 回显在读到整行之前已经写给操作者一侧；非阻塞读把它取完，随后的 WouldBlock 不是失败。
        let mut echoed = Vec::new();
        let _ = operator.read_to_end(&mut echoed);
        let echoed = String::from_utf8_lossy(&echoed);
        assert!(!echoed.contains("s3cret"), "{echoed:?}");
        assert!(echoed.contains('\n'), "{echoed:?}");

        drop(hidden);
        assert!(echoes(&terminal));
    }

    /// 管道与文件不是终端：关回显失败并报出原因，调用方按用法错误结束。
    #[test]
    fn a_file_is_not_a_terminal() {
        let file = File::open("/dev/null").expect("open /dev/null");
        assert!(EchoOff::on(file.as_fd()).is_err());
    }

    /// 守卫之前键入的一行已被回显，守卫把它丢弃，不会被当成回答读走；之后输入的行照常读到且不回显。
    #[test]
    fn a_line_typed_before_the_guard_is_discarded() {
        let (mut operator, terminal) = pty();
        operator.write_all(b"y\n").expect("type ahead");
        echoed_until(&mut operator, "y");

        let _hidden = EchoOff::on(terminal.as_fd()).expect("a pty is a terminal");
        operator.write_all(b"typed-late\n").expect("type after");
        let mut typed = String::new();
        BufReader::new(&terminal)
            .read_line(&mut typed)
            .expect("read the line");
        assert_eq!(typed, "typed-late\n");
        let mut echoed = Vec::new();
        let _ = operator.read_to_end(&mut echoed);
        let echoed = String::from_utf8_lossy(&echoed);
        assert!(!echoed.contains("typed"), "{echoed:?}");
    }

    /// 一次粘贴进来的多行在守卫存活期间都不回显，逐行读到；守卫析构后回显恢复。
    #[test]
    fn pasted_lines_are_not_echoed_and_echo_returns_on_drop() {
        let (mut operator, terminal) = pty();
        let hidden = EchoOff::on(terminal.as_fd()).expect("a pty is a terminal");
        operator
            .write_all(b"first-secret\nsecond-secret\n")
            .expect("paste two lines");
        let mut reader = BufReader::new(&terminal);
        for expected in ["first-secret\n", "second-secret\n"] {
            let mut typed = String::new();
            reader.read_line(&mut typed).expect("read a line");
            assert_eq!(typed, expected);
        }
        let mut echoed = Vec::new();
        let _ = operator.read_to_end(&mut echoed);
        let echoed = String::from_utf8_lossy(&echoed);
        assert!(!echoed.contains("secret"), "{echoed:?}");

        drop(hidden);
        assert!(echoes(&terminal));
    }

    /// 操作者一侧关闭之后终端上读不到内容：按平台是 EOF 或读错误，调用方把两者都按没有输入结束。
    #[test]
    fn a_closed_operator_side_reads_as_no_input() {
        let (operator, terminal) = pty();
        let _hidden = EchoOff::on(terminal.as_fd()).expect("a pty is a terminal");
        drop(operator);
        let mut typed = String::new();
        let read = BufReader::new(&terminal).read_line(&mut typed);
        assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
        assert_eq!(typed, "");
    }
}
