//! 容器的启动参数、节点环境与分区规则：只拼文本，不调用 docker。

use std::net::Ipv4Addr;

pub const CLUSTER_PORT: u16 = 7900;
pub const GOSSIP_PORT: u16 = 7901;
const HTTP_PORT: u16 = 8080;
const MANAGEMENT_PORT: u16 = 9090;

pub struct Node {
    pub ip: Ipv4Addr,
    pub http: u16,
    pub management: u16,
    pub name: String,
}

/// 只写变量名：docker CLI 从自己的进程环境取值，密钥不出现在打印出来的命令行里。
pub fn environment(env: &[(String, String)]) -> Vec<String> {
    env.iter()
        .flat_map(|(key, _)| ["-e".to_owned(), key.clone()])
        .collect()
}

/// 业务端口离开回环：management 端口与 `KXED_ENV` 必填，local overlay 给出 `policy = "peer"` 与明文 cookie。
pub fn node_environment(node: &Node, seeds: &[String]) -> Vec<(String, String)> {
    [
        ("KXED_ENV", "local".to_owned()),
        ("KXED__SERVER__HTTP__BIND", format!("0.0.0.0:{HTTP_PORT}")),
        (
            "KXED__SERVER__MANAGEMENT__BIND",
            format!("0.0.0.0:{MANAGEMENT_PORT}"),
        ),
        ("KXED__SERVER__TCP__BIND", "127.0.0.1:9000".to_owned()),
        ("KXED__SERVER__UDP__BIND", "127.0.0.1:9001".to_owned()),
        (
            "KXED__FABRIC__CLUSTER__BIND",
            format!("{}:{CLUSTER_PORT}", node.ip),
        ),
        (
            "KXED__FABRIC__GOSSIP__BIND",
            format!("{}:{GOSSIP_PORT}", node.ip),
        ),
        ("KXED__FABRIC__SEEDS", seeds.join(",")),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

/// 容器不带 `--rm`：停机后还要读退出码，删除由放置的 Drop 负责。
pub fn run_args(node: &Node, network: &str) -> Vec<String> {
    let mut args: Vec<String> = ["run", "-d", "--init", "--pull", "never"]
        .map(str::to_owned)
        .into();
    for (flag, value) in [
        ("--name", node.name.clone()),
        ("--network", network.to_owned()),
        ("--ip", node.ip.to_string()),
        ("-p", format!("127.0.0.1:{}:{HTTP_PORT}", node.http)),
        (
            "-p",
            format!("127.0.0.1:{}:{MANAGEMENT_PORT}", node.management),
        ),
    ] {
        args.extend([flag.to_owned(), value]);
    }
    args
}

/// 与 `benchmark/src/launch/partition.rs` 同一张表：只丢来自 `sources` 的 Fabric 入站，目的端口与源端口各一条。
pub fn filter_table(sources: &[Ipv4Addr]) -> String {
    let mut table =
        String::from("*filter\n:INPUT ACCEPT [0:0]\n:FORWARD ACCEPT [0:0]\n:OUTPUT ACCEPT [0:0]\n");
    for source in sources {
        for (protocol, port) in [("tcp", CLUSTER_PORT), ("udp", GOSSIP_PORT)] {
            for side in ["--dport", "--sport"] {
                table.push_str(&format!(
                    "-A INPUT -s {source}/32 -p {protocol} -m {protocol} {side} {port} -j DROP\n"
                ));
            }
        }
    }
    table.push_str("COMMIT\n");
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partition_table_drops_fabric_traffic_from_each_source_in_both_directions() {
        let table = filter_table(&[Ipv4Addr::new(172, 30, 9, 11)]);
        for rule in [
            "-A INPUT -s 172.30.9.11/32 -p tcp -m tcp --dport 7900 -j DROP",
            "-A INPUT -s 172.30.9.11/32 -p tcp -m tcp --sport 7900 -j DROP",
            "-A INPUT -s 172.30.9.11/32 -p udp -m udp --dport 7901 -j DROP",
            "-A INPUT -s 172.30.9.11/32 -p udp -m udp --sport 7901 -j DROP",
        ] {
            assert!(table.contains(rule), "{rule} missing from {table}");
        }
        assert!(table.starts_with("*filter\n") && table.ends_with("COMMIT\n"));
        assert!(!table.contains("8080") && !table.contains("9090"));
    }

    #[test]
    fn healing_restores_an_empty_filter_table() {
        assert_eq!(
            filter_table(&[]),
            "*filter\n:INPUT ACCEPT [0:0]\n:FORWARD ACCEPT [0:0]\n:OUTPUT ACCEPT [0:0]\nCOMMIT\n"
        );
    }

    #[test]
    fn a_node_runs_detached_with_a_fixed_ip_and_loopback_published_ports() {
        let node = Node {
            ip: Ipv4Addr::new(172, 30, 9, 10),
            http: 21000,
            management: 21001,
            name: "kxed-fly-partition-ab-node-0".to_owned(),
        };
        let args = run_args(&node, "kxed-fly-partition-ab");
        let expected: Vec<String> = [
            "run",
            "-d",
            "--init",
            "--pull",
            "never",
            "--name",
            "kxed-fly-partition-ab-node-0",
            "--network",
            "kxed-fly-partition-ab",
            "--ip",
            "172.30.9.10",
            "-p",
            "127.0.0.1:21000:8080",
            "-p",
            "127.0.0.1:21001:9090",
        ]
        .map(str::to_owned)
        .into();
        assert_eq!(args, expected);
        let env = node_environment(&node, &["172.30.9.11:7901".to_owned()]);
        let value = |key: &str| {
            env.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value("KXED_ENV"), Some("local"));
        assert_eq!(
            value("KXED__FABRIC__CLUSTER__BIND"),
            Some("172.30.9.10:7900")
        );
        assert_eq!(value("KXED__FABRIC__SEEDS"), Some("172.30.9.11:7901"));
        assert_eq!(
            value("KXED__SERVER__MANAGEMENT__BIND"),
            Some("0.0.0.0:9090")
        );
        let secret = [("KXED__FABRIC__PSK".to_owned(), "do-not-print".to_owned())];
        assert_eq!(environment(&secret), ["-e", "KXED__FABRIC__PSK"]);
    }
}
