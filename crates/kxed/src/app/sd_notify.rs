//! 原生 systemd `sd_notify` 与 `WATCHDOG_USEC` 集成：零额外依赖、零 `unsafe`，非 systemd 环境静默 no-op。

use crate::runtime::Runtime;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::task::AbortOnDropHandle;

const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";
const WATCHDOG_USEC: &str = "WATCHDOG_USEC";
const WATCHDOG_PID: &str = "WATCHDOG_PID";
const MIN_WATCHDOG_INTERVAL: Duration = Duration::from_millis(50);

/// systemd 通知句柄：持有解析后的 `NOTIFY_SOCKET` 与可选看门狗周期。
#[derive(Clone, Debug)]
pub(super) struct SdNotifier {
    #[cfg(unix)]
    socket: String,
    watchdog_interval: Option<Duration>,
}

impl SdNotifier {
    /// 从当前进程环境解析 `NOTIFY_SOCKET`、`WATCHDOG_USEC` 与 `WATCHDOG_PID`；未设置或无效时返回 `None`。
    pub(super) fn from_process_env() -> Option<Self> {
        let socket = std::env::var(NOTIFY_SOCKET).ok()?;
        let watchdog_usec = std::env::var(WATCHDOG_USEC).ok();
        let watchdog_pid = std::env::var(WATCHDOG_PID).ok();
        Self::from_parts(
            socket,
            watchdog_usec.as_deref(),
            watchdog_pid.as_deref(),
            std::process::id(),
        )
    }

    pub(super) fn from_parts(
        socket: String,
        watchdog_usec: Option<&str>,
        watchdog_pid: Option<&str>,
        current_pid: u32,
    ) -> Option<Self> {
        if !valid_socket_path(&socket) {
            return None;
        }
        let watchdog_interval = parse_watchdog_interval(watchdog_usec, watchdog_pid, current_pid);
        Some(Self {
            #[cfg(unix)]
            socket,
            watchdog_interval,
        })
    }

    pub(super) fn notify_ready(&self) {
        self.send("READY=1\nSTATUS=Ready\n");
    }

    pub(super) fn notify_status(&self, status: &str) {
        let sanitized: String = status
            .chars()
            .map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch })
            .collect();
        self.send(&format!("STATUS={}\n", sanitized.trim()));
    }

    pub(super) fn notify_stopping(&self) {
        self.send("STOPPING=1\nSTATUS=Stopping\n");
    }

    pub(super) fn notify_watchdog(&self) {
        self.send("WATCHDOG=1\n");
    }

    /// 仅当 `WATCHDOG_USEC` 启用且 PID 匹配时启动后台喂狗任务；`runtime.is_operational()` 为假时停止喂狗。
    pub(super) fn spawn_watchdog(&self, runtime: Arc<Runtime>) -> Option<AbortOnDropHandle<()>> {
        let interval = self.watchdog_interval?;
        let notifier = self.clone();
        let handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            loop {
                ticker.tick().await;
                if !runtime.is_operational() {
                    tracing::warn!(
                        target: "kxed::plugin",
                        "runtime is no longer operational; stopping systemd watchdog pings"
                    );
                    break;
                }
                notifier.notify_watchdog();
            }
        });
        Some(AbortOnDropHandle::new(handle))
    }

    #[cfg(unix)]
    fn send(&self, state: &str) {
        if let Err(error) = send_datagram(&self.socket, state.as_bytes()) {
            tracing::warn!(
                target: "kxed::plugin",
                error = %error,
                "failed to deliver systemd sd_notify datagram"
            );
        }
    }

    #[cfg(not(unix))]
    fn send(&self, _state: &str) {}
}

fn valid_socket_path(socket: &str) -> bool {
    socket.len() >= 2 && (socket.starts_with('/') || socket.starts_with('@'))
}

fn parse_watchdog_interval(
    watchdog_usec: Option<&str>,
    watchdog_pid: Option<&str>,
    current_pid: u32,
) -> Option<Duration> {
    if let Some(pid_text) = watchdog_pid.filter(|text| !text.is_empty()) {
        let target_pid: u32 = pid_text.parse().ok()?;
        if target_pid != current_pid {
            return None;
        }
    }
    let usec: u64 = watchdog_usec?.parse().ok()?;
    if usec == 0 {
        return None;
    }
    Some(Duration::from_micros(usec / 2).max(MIN_WATCHDOG_INTERVAL))
}

#[cfg(unix)]
fn send_datagram(socket: &str, payload: &[u8]) -> std::io::Result<()> {
    let datagram = std::os::unix::net::UnixDatagram::unbound()?;
    if let Some(abstract_name) = socket.strip_prefix('@') {
        return send_abstract(&datagram, abstract_name, payload);
    }
    datagram.send_to(payload, socket)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn send_abstract(
    datagram: &std::os::unix::net::UnixDatagram,
    name: &str,
    payload: &[u8],
) -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    let addr = std::os::unix::net::SocketAddr::from_abstract_name(name)?;
    datagram.send_to_addr(payload, &addr)?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn send_abstract(
    _datagram: &std::os::unix::net::UnixDatagram,
    _name: &str,
    _payload: &[u8],
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "abstract unix sockets are only supported on Linux",
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixDatagram;

    fn recv_text(sock: &UnixDatagram) -> String {
        let mut buf = [0_u8; 64];
        let n = sock.recv(&mut buf).expect("datagram");
        String::from_utf8(buf[..n].to_vec()).expect("utf8")
    }

    #[test]
    fn sends_ready_watchdog_and_stopping_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notify.sock");
        let server = UnixDatagram::bind(&path).unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();

        let notifier =
            SdNotifier::from_parts(path.display().to_string(), Some("200000"), Some("42"), 42)
                .expect("notifier");
        assert_eq!(notifier.watchdog_interval, Some(Duration::from_millis(100)));

        notifier.notify_ready();
        notifier.notify_status("Draining");
        notifier.notify_status("Draining\nREADY=1\r\n");
        notifier.notify_watchdog();
        notifier.notify_stopping();

        assert_eq!(recv_text(&server), "READY=1\nSTATUS=Ready\n");
        assert_eq!(recv_text(&server), "STATUS=Draining\n");
        assert_eq!(recv_text(&server), "STATUS=Draining READY=1\n");
        assert_eq!(recv_text(&server), "WATCHDOG=1\n");
        assert_eq!(recv_text(&server), "STOPPING=1\nSTATUS=Stopping\n");
    }

    #[test]
    fn rejects_mismatched_watchdog_pid_and_invalid_usec() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notify.sock").display().to_string();

        let mismatched =
            SdNotifier::from_parts(path.clone(), Some("200000"), Some("99"), 42).unwrap();
        assert_eq!(mismatched.watchdog_interval, None);

        let zero = SdNotifier::from_parts(path.clone(), Some("0"), None, 42).unwrap();
        assert_eq!(zero.watchdog_interval, None);

        let bad = SdNotifier::from_parts(path, Some("not-a-number"), None, 42).unwrap();
        assert_eq!(bad.watchdog_interval, None);

        assert!(SdNotifier::from_parts(String::new(), None, None, 42).is_none());
        assert!(SdNotifier::from_parts("relative.sock".into(), None, None, 42).is_none());
    }
}
