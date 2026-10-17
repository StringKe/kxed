use std::io::{Error, ErrorKind};

/// 读写错误说明对端已不在，而不是本端故障：RST、关闭、keepalive 或 `TCP_USER_TIMEOUT` 超时，
/// 以及 ICMP 报告的不可达、拒绝与管理禁止（IPv6 下表现为 `EACCES`）。
pub fn is_peer_departure(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionRefused
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
    ) || error.raw_os_error().is_some_and(icmp_departure)
}

#[cfg(unix)]
fn icmp_departure(code: i32) -> bool {
    #[cfg(target_os = "linux")]
    if code == libc::ENONET {
        return true;
    }
    matches!(
        code,
        libc::EHOSTDOWN | libc::EPROTO | libc::ENOPROTOOPT | libc::EACCES
    )
}

#[cfg(not(unix))]
fn icmp_departure(_code: i32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::is_peer_departure;
    use std::io::{Error, ErrorKind};

    #[test]
    fn icmp_rejections_and_local_faults_are_told_apart() {
        assert!(is_peer_departure(&Error::from(
            ErrorKind::ConnectionRefused
        )));
        #[cfg(unix)]
        for code in [
            libc::EHOSTDOWN,
            libc::EPROTO,
            libc::ENOPROTOOPT,
            libc::EACCES,
        ] {
            assert!(is_peer_departure(&Error::from_raw_os_error(code)), "{code}");
        }
        #[cfg(target_os = "linux")]
        assert!(is_peer_departure(&Error::from_raw_os_error(libc::ENONET)));
        assert!(!is_peer_departure(&Error::from(ErrorKind::OutOfMemory)));
        #[cfg(unix)]
        assert!(!is_peer_departure(&Error::from_raw_os_error(libc::EMFILE)));
    }
}
