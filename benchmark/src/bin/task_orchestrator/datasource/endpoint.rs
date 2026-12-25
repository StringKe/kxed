//! 分区规则按 IP 与端口匹配；控制进程不解析主机名，因为容器内解析的结果可能不同，所以只接受 IPv4 字面量。

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

pub fn parse(url: &str) -> Result<SocketAddr, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or("datasource URL lacks a scheme")?;
    let default = match scheme {
        "postgres" | "postgresql" => 5432,
        "mysql" => 3306,
        "redis" | "rediss" | "valkey" | "valkeys" => 6379,
        other => {
            return Err(format!(
                "datasource partition does not support scheme {other:?}"
            ));
        }
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let address = authority
        .rsplit_once('@')
        .map_or(authority, |(_, address)| address);
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .map_err(|_| format!("invalid datasource port {port:?}"))?,
        ),
        None => (address, default),
    };
    let ip: Ipv4Addr = host.parse().map_err(|_| {
        format!("datasource partition needs an IPv4 literal host that every instance dials, got {host:?}")
    })?;
    Ok(SocketAddr::V4(SocketAddrV4::new(ip, port)))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn endpoints_follow_scheme_defaults_and_explicit_ports() {
        let cases = [
            (
                "postgres://bench:secret@172.29.77.250/kxed_bench",
                "172.29.77.250:5432",
            ),
            (
                "postgresql://172.29.77.250:6543/db?sslmode=disable",
                "172.29.77.250:6543",
            ),
            ("mysql://root:pw@10.0.0.5/kxed", "10.0.0.5:3306"),
            ("mysql://root@10.0.0.6:4000/kxed", "10.0.0.6:4000"),
            ("redis://10.0.0.7", "10.0.0.7:6379"),
            ("valkey://:pw@10.0.0.8:6380/0", "10.0.0.8:6380"),
        ];
        for (url, expected) in cases {
            assert_eq!(parse(url).unwrap().to_string(), expected, "{url}");
        }
    }

    #[test]
    fn hostnames_and_unknown_schemes_are_rejected() {
        assert!(parse("postgres://bench@db.internal/kxed").is_err());
        assert!(parse("sqlite://kxed.sqlite").is_err());
        assert!(parse("mysql://10.0.0.5:port/kxed").is_err());
        assert!(parse("10.0.0.5:5432").is_err());
    }
}
