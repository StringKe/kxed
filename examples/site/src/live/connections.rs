//! `/live/ws` 的连接名额：全站同时在线数、每个来源同时在线数与每分钟新建数，状态只在进程内存里。

use super::limits::{Limiter, PAGE_KEYS};
use kxed::http::source_prefix;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 每个来源 IP 同时在线的连接数与每分钟新建的连接数；IPv6 按 /64 归并，取不到地址的连接只受全站上限。
pub struct Connections {
    open: Mutex<(usize, HashMap<IpAddr, usize>)>,
    opened: Limiter<IpAddr>,
}

pub const MAX_OPEN: usize = 256;
pub const MAX_OPEN_PER_IP: usize = 6;
pub const OPENED_PER_MINUTE: usize = 20;

impl Default for Connections {
    fn default() -> Self {
        Self {
            open: Mutex::new((0, HashMap::new())),
            opened: Limiter::new(OPENED_PER_MINUTE, Duration::from_secs(60), PAGE_KEYS),
        }
    }
}

/// 一条连接占着的名额，drop 时归还。
pub struct Slot<'a> {
    owner: &'a Connections,
    ip: Option<IpAddr>,
}

impl Connections {
    /// `None` 表示握手请求没有来源地址：不按 IP 限，只占全站上限。
    pub fn admit(&self, ip: Option<IpAddr>) -> Option<Slot<'_>> {
        self.admit_at(ip, Instant::now())
    }

    fn admit_at(&self, ip: Option<IpAddr>, now: Instant) -> Option<Slot<'_>> {
        let ip = ip.map(source_prefix);
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let per_ip = ip.map_or(0, |ip| open.1.get(&ip).copied().unwrap_or(0));
        let refused = open.0 >= MAX_OPEN
            || per_ip >= MAX_OPEN_PER_IP
            || ip.is_some_and(|ip| self.opened.admit(&ip, now).is_err());
        if refused {
            return None;
        }
        open.0 += 1;
        if let Some(ip) = ip {
            *open.1.entry(ip).or_default() += 1;
        }
        Some(Slot { owner: self, ip })
    }

    #[cfg(test)]
    fn open(&self) -> usize {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).0
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut open = self
            .owner
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        open.0 = open.0.saturating_sub(1);
        let Some(ip) = self.ip else {
            return;
        };
        if let Some(count) = open.1.get_mut(&ip) {
            *count -= 1;
            if *count == 0 {
                open.1.remove(&ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_slots_are_capped_per_address_and_returned_on_drop() {
        let connections = Connections::default();
        let ip: IpAddr = [203, 0, 113, 7].into();
        let now = Instant::now();
        let held: Vec<_> = (0..MAX_OPEN_PER_IP)
            .map(|_| {
                connections
                    .admit_at(Some(ip), now)
                    .expect("within the per-address cap")
            })
            .collect();
        assert!(connections.admit_at(Some(ip), now).is_none());
        assert!(connections
            .admit_at(Some([203, 0, 113, 8].into()), now)
            .is_some());
        drop(held);
        assert_eq!(connections.open(), 0);
        assert!(connections.admit_at(Some(ip), now).is_some());
    }

    #[test]
    fn connections_without_an_address_only_use_the_global_cap() {
        let connections = Connections::default();
        let now = Instant::now();
        let unknown: Vec<_> = (0..MAX_OPEN_PER_IP)
            .map(|_| {
                connections
                    .admit_at(None, now)
                    .expect("within the global cap")
            })
            .collect();
        assert!(
            connections.admit_at(None, now).is_some(),
            "connections without an address are not capped per address"
        );
        drop(unknown);
    }

    #[test]
    fn ipv6_neighbours_share_one_bucket_per_64() {
        let connections = Connections::default();
        let now = Instant::now();
        let subnet: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let neighbour: IpAddr = "2001:db8:1:2:ffff::2".parse().unwrap();
        let elsewhere: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        let mut same: Vec<_> = (0..MAX_OPEN_PER_IP - 1)
            .map(|_| {
                connections
                    .admit_at(Some(subnet), now)
                    .expect("room in the /64")
            })
            .collect();
        same.push(
            connections
                .admit_at(Some(neighbour), now)
                .expect("the neighbour fills the sixth place of the same /64"),
        );
        assert!(connections.admit_at(Some(neighbour), now).is_none());
        assert!(connections.admit_at(Some(elsewhere), now).is_some());
        same.into_iter().for_each(drop);
    }
}
