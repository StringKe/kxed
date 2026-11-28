use crate::support::config_layer::{FULL_BACKEND_PROCESS_LOCAL, PROCESS_LOCAL_KEY};
use std::net::Ipv4Addr;

pub const NODES: usize = 3;
pub(super) const NETWORK: &str = "kxed-upgrade-mix";
pub(super) const SUBNET: &str = "172.31.97.0/24";
pub(super) const VOLUME: &str = "kxed-upgrade-mix-data";
pub const DATA: &str = "/var/lib/kxed";
const CLUSTER_PORT: u16 = 7900;
const GOSSIP_PORT: u16 = 7901;
/// full-backend 的密钥；经 `--env NAME` 从 docker CLI 的环境传入，取值不出现在 argv 里。
pub const SECRETS: [&str; 3] = [
    "KXED__AUTH__JWT__SECRET",
    "KXED__SESSION__COOKIE__PROTECTION__KEY",
    "KXED__FABRIC__PSK",
];

pub type Env = Vec<(&'static str, String)>;

pub(super) fn container(index: usize) -> String {
    format!("{NETWORK}-{index}")
}

fn ip(index: usize) -> Ipv4Addr {
    let host = u8::try_from(10 + index).expect("the node index fits the subnet");
    Ipv4Addr::new(172, 31, 97, host)
}

fn fabric_env(index: usize) -> Env {
    let address = ip(index);
    let seeds: Vec<String> = (0..NODES)
        .filter(|other| *other != index)
        .map(|other| format!("{}:{GOSSIP_PORT}", ip(other)))
        .collect();
    vec![
        (
            "KXED__FABRIC__CLUSTER__BIND",
            format!("{address}:{CLUSTER_PORT}"),
        ),
        (
            "KXED__FABRIC__GOSSIP__BIND",
            format!("{address}:{GOSSIP_PORT}"),
        ),
        ("KXED__FABRIC__SEEDS", seeds.join(",")),
        (
            "KXED__FABRIC__PLACEMENT__QUORUM",
            (NODES / 2 + 1).to_string(),
        ),
    ]
}

pub fn full_backend_env() -> Env {
    vec![
        (
            "KXED__TASKS__STORAGE__URL",
            format!("sqlite://{DATA}/tasks.sqlite?mode=rwc"),
        ),
        // 业务账本（durable 订阅者与 Cron tick 各写的行）放在同一个 volume 里，基线与 HEAD 进程读写同一份。
        (
            "KXED__DATABASE__URL",
            format!("sqlite://{DATA}/business.sqlite?mode=rwc"),
        ),
        ("KXED__TASKS__STORAGE__LEASE_DURATION", "3s".to_owned()),
        ("KXED__TASKS__STORAGE__POLL_INTERVAL", "50ms".to_owned()),
        (PROCESS_LOCAL_KEY, FULL_BACKEND_PROCESS_LOCAL.to_owned()),
        ("KXED__SECURITY__TRUSTED_PROXY__POLICY", "peer".to_owned()),
        // 全部负载来自 docker 网关一个限流键；本场景验证混跑，不验证按 IP 限流。
        (
            "KXED__SECURITY__RATE_LIMIT__REQUESTS_PER_SECOND",
            "20000".to_owned(),
        ),
        ("KXED__SECURITY__RATE_LIMIT__BURST", "40000".to_owned()),
    ]
}

/// 一个承接请求的节点容器；`app` 是应用自己的环境，密钥只写名字。
pub(super) fn run_args(
    index: usize,
    image: &str,
    (http, management): (u16, u16),
    app: &Env,
    secrets: &[&str],
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "run".to_owned(),
        "--detach".to_owned(),
        "--name".to_owned(),
        container(index),
        "--label".to_owned(),
        format!("{NETWORK}=1"),
        "--network".to_owned(),
        NETWORK.to_owned(),
        "--ip".to_owned(),
        ip(index).to_string(),
        "--publish".to_owned(),
        format!("127.0.0.1:{http}:8080"),
        "--publish".to_owned(),
        format!("127.0.0.1:{management}:9090"),
    ];
    args.extend(shared_args(fabric_env(index).iter().chain(app), secrets));
    args.push(image.to_owned());
    args
}

pub(super) fn shared_args<'a>(
    env: impl Iterator<Item = &'a (&'static str, String)>,
    secrets: &[&str],
) -> Vec<String> {
    let mut args = vec!["--volume".to_owned(), format!("{VOLUME}:{DATA}")];
    for (key, value) in env {
        args.extend(["--env".to_owned(), format!("{key}={value}")]);
    }
    for name in secrets {
        args.extend(["--env".to_owned(), (*name).to_owned()]);
    }
    args
}
