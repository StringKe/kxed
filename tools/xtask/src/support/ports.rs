use anyhow::{bail, Result};
use std::net::{TcpListener, UdpSocket};

/// 低于 macOS（49152 起）与 Linux（32768 起）的临时端口范围：其他进程的出站连接不会在释放后、子进程绑定前占走这些端口。
const RANGE: std::ops::Range<u16> = 20_000..32_768;

/// 为一组子进程预留本机端口。选出的端口在 `Ports` 存活期间保持绑定，组内不重复；拉起子进程前丢弃它。
pub struct Ports {
    next: u16,
    tcp: Vec<TcpListener>,
    udp: Vec<UdpSocket>,
}

impl Ports {
    pub fn new() -> Result<Self> {
        let mut seed = [0_u8; 2];
        getrandom::fill(&mut seed).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
        let span = RANGE.end - RANGE.start;
        Ok(Self {
            next: RANGE.start + u16::from_le_bytes(seed) % span,
            tcp: Vec::new(),
            udp: Vec::new(),
        })
    }

    pub fn tcp(&mut self) -> Result<u16> {
        for _ in RANGE {
            let port = self.advance();
            if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
                self.tcp.push(listener);
                return Ok(port);
            }
        }
        bail!("no free TCP port in {RANGE:?}")
    }

    pub fn udp(&mut self) -> Result<u16> {
        for _ in RANGE {
            let port = self.advance();
            if let Ok(socket) = UdpSocket::bind(("127.0.0.1", port)) {
                self.udp.push(socket);
                return Ok(port);
            }
        }
        bail!("no free UDP port in {RANGE:?}")
    }

    fn advance(&mut self) -> u16 {
        let port = self.next;
        self.next = if port + 1 >= RANGE.end {
            RANGE.start
        } else {
            port + 1
        };
        port
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_ports_are_distinct_and_outside_the_ephemeral_range() {
        let mut ports = Ports::new().unwrap();
        let mut taken: Vec<u16> = (0..16).map(|_| ports.tcp().unwrap()).collect();
        taken.extend((0..16).map(|_| ports.udp().unwrap()));
        assert!(taken.iter().all(|port| RANGE.contains(port)));
        let tcp: std::collections::BTreeSet<_> = taken[..16].iter().collect();
        let udp: std::collections::BTreeSet<_> = taken[16..].iter().collect();
        assert_eq!((tcp.len(), udp.len()), (16, 16));
        assert!(TcpListener::bind(("127.0.0.1", taken[0])).is_err());
    }
}
