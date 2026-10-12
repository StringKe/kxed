//! 终端回显的开关，直接操作进程继承来的 fd。命令经 `systemd-run --pipe` 这类包装执行时进程没有控制终端，
//! `/dev/tty` 打不开，重新打开 `/dev/stdin` 又要求对调用者的终端设备有权限；继承来的 fd 在这两种情况下都可用。
//! 不用 rpassword：它只对自己按路径打开的终端设 termios，读调用方给的 reader 时不关回显。

use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

/// 存活期间终端不回显输入，回车照常换行；析构时恢复原设置。
pub(super) struct EchoOff {
    terminal: OwnedFd,
    saved: libc::termios,
}

impl EchoOff {
    pub(super) fn on(terminal: BorrowedFd<'_>) -> io::Result<Self> {
        let terminal = terminal.try_clone_to_owned()?;
        let saved = attributes(terminal.as_fd())?;
        let mut hidden = saved;
        hidden.c_lflag &= !libc::ECHO;
        hidden.c_lflag |= libc::ECHONL;
        apply(terminal.as_fd(), &hidden)?;
        Ok(Self { terminal, saved })
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        let _ = apply(self.terminal.as_fd(), &self.saved);
    }
}

#[allow(unsafe_code)]
fn attributes(terminal: BorrowedFd<'_>) -> io::Result<libc::termios> {
    let mut attributes = MaybeUninit::<libc::termios>::uninit();
    // SAFETY: fd 在借用期间打开着，指针指向一块足够大的可写内存；tcgetattr 返回 0 时已写满整个结构。
    unsafe {
        if libc::tcgetattr(terminal.as_raw_fd(), attributes.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(attributes.assume_init())
    }
}

#[allow(unsafe_code)]
fn apply(terminal: BorrowedFd<'_>, attributes: &libc::termios) -> io::Result<()> {
    // SAFETY: fd 在借用期间打开着，`attributes` 是 tcgetattr 填出的完整结构。
    let applied = unsafe { libc::tcsetattr(terminal.as_raw_fd(), libc::TCSANOW, attributes) };
    if applied == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::fd::FromRawFd;

    /// 一对伪终端：前者是操作者一侧（非阻塞，读得到终端回显的内容），后者是命令进程拿到的终端。
    #[allow(unsafe_code)]
    fn pty() -> (File, File) {
        let (mut operator, mut terminal) = (0, 0);
        // SAFETY: 前两个指针指向本函数的局部整数，其余可选参数传空；成功后两个 fd 归返回的 File 独占。
        unsafe {
            let opened = libc::openpty(
                &mut operator,
                &mut terminal,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            assert_eq!(opened, 0, "{}", io::Error::last_os_error());
            let nonblocking = libc::fcntl(operator, libc::F_SETFL, libc::O_NONBLOCK);
            assert_eq!(nonblocking, 0, "{}", io::Error::last_os_error());
            (File::from_raw_fd(operator), File::from_raw_fd(terminal))
        }
    }

    fn echoes(terminal: &File) -> bool {
        let attributes = attributes(terminal.as_fd()).expect("terminal attributes");
        attributes.c_lflag & libc::ECHO != 0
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
}
