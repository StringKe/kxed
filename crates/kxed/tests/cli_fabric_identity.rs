#![cfg(feature = "testing")]
//! 命令进程不带部署配置里的集群身份：`fabric.psk`、`fabric.psk_accept`、advertise 与 `fabric.pod_ip` 都被拿掉，Fabric 只在回环上监听，密钥材料是进程内随机生成的，不是集群 PSK。

use kxed::command::{Cell, Record};
use kxed::config::ConfigRepository;
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed_runtime::fabric::{FabricHandle, FabricSettings};
use std::net::SocketAddr;
use std::path::Path;

const CLUSTER_PSK: &str = "cluster-psk-0123456789abcdef0123456789abcdef";
const PREVIOUS_PSK: &str = "previous-psk-0123456789abcdef0123456789abcdef";
const ADVERTISE: &str = "10.0.1.10:7900";

/// 报告命令进程自己的 Fabric 身份：运行中的监听与 advertise 地址，以及它的配置解析出的密钥材料是不是集群 PSK。
#[derive(Command)]
#[command(name = "fabric identity")]
struct FabricIdentity {}

impl Command for FabricIdentity {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let fabric = ctx.require_state::<FabricHandle>()?;
        let repository = ctx.require_state::<ConfigRepository>()?;
        let config = FabricSettings::from_repository(&repository).map_err(AppErr::internal)?;
        let psk = config.psk.as_ref();
        let cluster_psk = psk.is_some_and(|psk| psk.primary.expose_secret() == CLUSTER_PSK);
        let text = |address: Option<SocketAddr>| address.map(|address| address.to_string());
        Ok(Record::new()
            .field("has_key", psk.is_some())
            .field("cluster_psk", cluster_psk)
            .field("accept_key", psk.is_some_and(|psk| psk.accept.is_some()))
            .field("seeds", config.seeds.len())
            .field("bound", Cell::opt(text(fabric.cluster_bound())))
            .field("advertise", Cell::opt(text(fabric.cluster_advertise())))
            .into())
    }
}

/// 多节点生产部署的样子：集群 PSK 加轮换用的接受钥，通配 bind，回环之外的 advertise、`pod_ip` 与 seeds。
fn deployment(directory: &Path) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    let mut loader = ConfigLoader::testing();
    for (key, value) in [
        (
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        ),
        ("server.http.bind", "127.0.0.1:0".to_owned()),
        ("fabric.psk", CLUSTER_PSK.to_owned()),
        ("fabric.psk_accept", PREVIOUS_PSK.to_owned()),
        ("fabric.cluster.bind", "0.0.0.0:7900".to_owned()),
        ("fabric.gossip.bind", "0.0.0.0:7901".to_owned()),
        ("fabric.cluster.advertise", ADVERTISE.to_owned()),
        ("fabric.gossip.advertise", "10.0.1.10:7901".to_owned()),
        ("fabric.pod_ip", "10.0.1.10".to_owned()),
        ("fabric.advertise_cidr", "10.0.0.0/8".to_owned()),
        ("fabric.discovery.mode", "storage".to_owned()),
        ("fabric.seeds", "10.0.1.11:7901".to_owned()),
    ] {
        loader = loader.with_override(key, value).unwrap();
    }
    loader
        .with_override("fabric.placement.expected_nodes", 3)
        .unwrap()
}

/// 同一份部署写在配置文件里：真实部署的值来自文件层与环境变量层，都排在命令进程写入的 override 层之前。
fn deployment_from_files(directory: &Path) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    let config = directory.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let fabric = format!(
        "psk = \"{CLUSTER_PSK}\"\npsk_accept = \"{PREVIOUS_PSK}\"\npod_ip = \"10.0.1.10\"\n\
         seeds = [\"10.0.1.11:7901\"]\n\n\
         [cluster]\nbind = \"0.0.0.0:7900\"\nadvertise = \"{ADVERTISE}\"\n\n\
         [gossip]\nbind = \"0.0.0.0:7901\"\nadvertise = \"10.0.1.10:7901\"\n\n\
         [placement]\nexpected_nodes = 3\n"
    );
    std::fs::write(config.join("fabric.toml"), fabric).unwrap();
    ConfigLoader::testing()
        .config_dir(config)
        .read_files(true)
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .unwrap()
}

/// 同一份部署写在根目录 `.env` 里：容器与 systemd 部署常把 PSK 放进 env 文件，来源同样排在 override 层之前。
fn deployment_from_dotenv(directory: &Path) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    let root = directory.join("dotenv");
    std::fs::create_dir_all(&root).unwrap();
    let dotenv = format!(
        "KXED__FABRIC__PSK={CLUSTER_PSK}\nKXED__FABRIC__PSK_ACCEPT={PREVIOUS_PSK}\n\
         KXED__FABRIC__POD_IP=10.0.1.10\nKXED__FABRIC__SEEDS=10.0.1.11:7901\n\
         KXED__FABRIC__CLUSTER__BIND=0.0.0.0:7900\nKXED__FABRIC__CLUSTER__ADVERTISE={ADVERTISE}\n\
         KXED__FABRIC__GOSSIP__BIND=0.0.0.0:7901\nKXED__FABRIC__GOSSIP__ADVERTISE=10.0.1.10:7901\n\
         KXED__FABRIC__PLACEMENT__EXPECTED_NODES=3\n"
    );
    std::fs::write(root.join(".env"), dotenv).unwrap();
    ConfigLoader::testing()
        .root(root)
        .read_dotenv(true)
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .unwrap()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_command_process_drops_the_cluster_key_and_advertise_of_the_deployment() {
    let directory = tempfile::tempdir().unwrap();
    for deployment in [deployment, deployment_from_files, deployment_from_dotenv] {
        dropped_by_the_command_process(directory.path(), deployment).await;
    }
}

async fn dropped_by_the_command_process(directory: &Path, deployment: fn(&Path) -> ConfigLoader) {
    // 前提：这份部署配置本身解析出集群 PSK、接受钥与回环之外的 advertise。
    let deployed = deployment(directory).load().unwrap();
    let deployed = FabricSettings::from_repository(&deployed).unwrap();
    let cluster = deployed.psk.as_ref().expect("the deployment has a PSK");
    assert_eq!(cluster.primary.expose_secret(), CLUSTER_PSK);
    assert!(cluster.accept.is_some());
    assert_eq!(deployed.cluster_advertise.to_string(), ADVERTISE);
    assert_eq!(deployed.seeds.len(), 1);

    let outcome = App::new()
        .without_logging()
        .config(deployment(directory))
        .call(["fabric", "identity", "--json"])
        .await;
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let identity: Value = serde_json::from_str(outcome.stdout.trim())
        .unwrap_or_else(|error| panic!("{error}: {}", outcome.stdout));
    assert_eq!(identity["has_key"], true, "{identity}");
    assert_eq!(identity["cluster_psk"], false, "{identity}");
    assert_eq!(identity["accept_key"], false, "{identity}");
    assert_eq!(identity["seeds"], 0, "{identity}");
    for field in ["bound", "advertise"] {
        let address = identity[field].as_str().unwrap_or_default();
        let address: SocketAddr = address
            .parse()
            .unwrap_or_else(|error| panic!("{field}: {error}: {identity}"));
        assert!(address.ip().is_loopback(), "{field}: {identity}");
    }
}
