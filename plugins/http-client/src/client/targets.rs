//! `only_public_targets()` 与 `http_client.only_public_targets` 的地址判定：域名在建连用的 resolver 里判定，解析结果就是连接用的地址，两次解析之间改指内网的 DNS 记录因此无效；IP 字面量不经 resolver，由发出前判定。

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// 目标 host 解析到了非公网地址，请求没有发出。
#[derive(Debug, thiserror::Error)]
#[error("{host} resolves to a non-public address")]
pub(crate) struct NotPublic {
    host: String,
}

/// 只把全部地址都是公网的解析结果交给建连；端口 0 由 reqwest 按 URL 补上。
pub(super) struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            only_public(host, addrs)
        })
    }
}

/// 有一个地址不是公网就整体拒绝，不挑出其中的公网地址。
fn only_public(host: String, addrs: Vec<SocketAddr>) -> Result<Addrs, BoxError> {
    if addrs.iter().all(|addr| is_public(addr.ip())) {
        Ok(Box::new(addrs.into_iter()))
    } else {
        Err(Box::new(NotPublic { host }))
    }
}

/// URL 的 host 是 IP 字面量时判定它；域名留给 [`PublicOnly`]。
pub(super) fn literal_is_public(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.parse::<IpAddr>().ok().is_none_or(is_public)
}

/// 失败链上有 [`NotPublic`]：resolver 拒绝了目标。
pub(super) fn rejected(error: &reqwest::Error) -> bool {
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if cause.is::<NotPublic>() {
            return true;
        }
        source = cause.source();
    }
    false
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

/// 段表按 IANA special-purpose registry 不可全局路由的条目；100.64/10 是 CGNAT，含阿里云元数据 100.100.100.200，192.0.0/24 含 Oracle 云元数据 192.0.0.192；198.18/15 是基准测试段，240/4 是保留段（含广播）。
fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)))
}

/// NAT64（64:ff9b::/96）、SIIT IPv4-translated（::ffff:0:0:0/96）、6to4（2002::/16）与 ISATAP（*:0000:5efe:: / *:0200:5efe::）均校验内嵌 IPv4；其余内嵌段（::/96、64:ff9b:1::/48、Teredo 2001::/32）整段拒绝。
fn is_public_v6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || segments[..6] == [0, 0, 0, 0, 0xffff, 0] {
        let [.., w, x, y, z] = ip.octets();
        return is_public_v4(Ipv4Addr::new(w, x, y, z));
    }
    if segments[0] == 0x2002 {
        let [w, x] = segments[1].to_be_bytes();
        let [y, z] = segments[2].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(w, x, y, z));
    }
    if matches!(segments[4], 0x0000 | 0x0200) && segments[5] == 0x5efe {
        let [.., w, x, y, z] = ip.octets();
        if !is_public_v4(Ipv4Addr::new(w, x, y, z)) {
            return false;
        }
    }
    !(segments[..6] == [0; 6]
        || ip.is_multicast()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || not_globally_reachable_v6(segments))
}

/// IANA 标为不可全局路由的 IPv6 段：64:ff9b:1::/48、100::/64、2001::/23（含 Teredo 2001::/32 与基准测试段）、文档段 2001:db8::/32 与 3fff::/20、SRv6 5f00::/16，以及废弃的站点本地 fec0::/10。
fn not_globally_reachable_v6(segments: [u16; 8]) -> bool {
    let [first, second, third, fourth, ..] = segments;
    (first == 0x64 && second == 0xff9b && third == 1)
        || (first == 0x100 && second == 0 && third == 0 && fourth == 0)
        || (first == 0x2001 && second < 0x200)
        || (first == 0x2001 && second == 0xdb8)
        || (first == 0x3fff && second < 0x1000)
        || first == 0x5f00
        || (first & 0xffc0) == 0xfec0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 0)
    }

    #[test]
    fn public_answers_pass_through_unchanged() {
        let answer = vec![
            addr("93.184.216.34"),
            addr("2606:2800:220:1:248:1893:25c8:1946"),
        ];
        let passed: Vec<SocketAddr> = only_public("example.com".to_owned(), answer.clone())
            .unwrap()
            .collect();
        assert_eq!(passed, answer);
    }

    #[test]
    fn one_private_address_rejects_the_whole_answer() {
        let error = only_public(
            "rebind.example".to_owned(),
            vec![addr("93.184.216.34"), addr("127.0.0.1")],
        )
        .err()
        .expect("a mixed answer is rejected");
        assert!(error.is::<NotPublic>(), "{error}");
    }

    #[test]
    fn internal_ranges_and_metadata_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.100.100.200",
            "192.0.0.192",
            "0.0.0.0",
            "0.1.2.3",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd00:ec2::254",
            "fec0::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:0:127.0.0.1",
            "::ffff:0:10.0.0.1",
            "::ffff:0:169.254.169.254",
            "2606:4700::5efe:127.0.0.1",
            "2606:4700::200:5efe:169.254.169.254",
            "fe80::200:5efe:8.8.8.8",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00:1::",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "198.18.0.1",
            "198.19.255.254",
            "240.0.0.1",
            "::7f00:1",
            "::a9fe:a9fe",
            "64:ff9b:1::a9fe:a9fe",
            "100::1",
            "2001::a9fe:a9fe",
            "2001:2::1",
            "2001:db8::1",
            "3fff::1",
            "5f00::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn ordinary_internet_addresses_are_public() {
        for ip in [
            "93.184.216.34",
            "8.8.8.8",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
            "::ffff:0:8.8.8.8",
            "2606:4700::200:5efe:8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
            "198.20.0.1",
            "223.255.255.1",
            "2001:4860:4860::8888",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn literal_hosts_are_judged_and_names_are_left_to_the_resolver() {
        for (url, public) in [
            ("http://127.0.0.1:8080/", false),
            ("http://[::1]/", false),
            ("http://[::ffff:127.0.0.1]/", false),
            ("http://2130706433/", false),
            ("https://169.254.169.254/latest/meta-data", false),
            ("https://93.184.216.34/", true),
            ("https://localhost/", true),
        ] {
            let url = reqwest::Url::parse(url).unwrap();
            assert_eq!(literal_is_public(&url), public, "{url}");
        }
    }
}
