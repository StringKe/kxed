//! TiDB 的 PD 加 TiKV 拓扑，供 C5b 写满 TiKV 的数据卷：单进程 unistore 预分配 value log，卷满后小写入仍成功；三个 `kxed-c4-` 容器共用 PD 的网络命名空间、彼此经 127.0.0.1 通信，TiDB 的端口在创建 PD 时发布或接入网络，只有 TiKV 的数据目录挂出（C5b 用限容量 tmpfs，C5 慢盘用可冻结的目录）。

use super::{Container, Kind, Mount, Placement};
use crate::support;
use anyhow::Result;
use std::net::SocketAddrV4;

const PD_IMAGE: &str = "pingcap/pd:v8.5.8";
const TIKV_IMAGE: &str = "pingcap/tikv:v8.5.8";
pub const TIKV_DATA: &str = "/data";
/// `reserve-space` 缺省 5GiB，小卷上一启动就判满；剩余空间低于它时 TiKV 的磁盘保护拒绝写入，raft engine 与 RocksDB 还有空间可写。
pub const TIKV_RESERVE_MIB: u32 = 32;

pub struct TikvCluster {
    /// 字段按 drop 顺序声明：共用 PD 网络命名空间的容器先删。
    pub tidb: Container,
    pub tikv: Container,
    _pd: Container,
}

impl TikvCluster {
    pub fn start(placement: &Placement, data: &Mount) -> Result<Self> {
        let placed = placement.place(Kind::Tidb.container_port())?;
        let pd = member("pd", placed.endpoint)?;
        let pd_name = pd.name.clone();
        let pd_image = support::registry::hub_image(PD_IMAGE);
        let mut args = vec!["run", "-d", "--name", pd_name.as_str()];
        args.extend(placed.args.iter().map(String::as_str));
        args.extend([
            pd_image.as_str(),
            "--name=pd",
            "--data-dir=/data/pd",
            "--client-urls=http://127.0.0.1:2379",
            "--peer-urls=http://127.0.0.1:2380",
            "--initial-cluster=pd=http://127.0.0.1:2380",
        ]);
        pd.docker(&args)?;
        let shared = format!("container:{pd_name}");

        let tikv = member("tikv", placed.endpoint)?;
        let [flag, value] = data.args(TIKV_DATA);
        let config = format!(
            r#"[storage]\nreserve-space = "{TIKV_RESERVE_MIB}MiB"\nreserve-raft-space = "0MiB"\n[storage.block-cache]\ncapacity = "128MiB"\n"#
        );
        let script = format!(
            "printf '{config}' > /tikv.toml && exec /tikv-server --addr=127.0.0.1:20160 --status-addr=127.0.0.1:20180 --pd=127.0.0.1:2379 --data-dir={TIKV_DATA}/tikv --config=/tikv.toml"
        );
        let tikv_image = support::registry::hub_image(TIKV_IMAGE);
        tikv.docker(&[
            "run",
            "-d",
            "--name",
            tikv.name.as_str(),
            "--network",
            shared.as_str(),
            flag.as_str(),
            value.as_str(),
            "--entrypoint",
            "sh",
            tikv_image.as_str(),
            "-c",
            script.as_str(),
        ])?;

        let tidb = member("tidb", placed.endpoint)?;
        let tidb_image = Kind::Tidb.image();
        tidb.docker(&[
            "run",
            "-d",
            "--name",
            tidb.name.as_str(),
            "--network",
            shared.as_str(),
            tidb_image.as_str(),
            "--store=tikv",
            "--path=127.0.0.1:2379",
            "-P",
            "4000",
            "--status=10080",
        ])?;
        let cluster = Self {
            tidb,
            tikv,
            _pd: pd,
        };
        cluster.tidb.wait_ready()?;
        Ok(cluster)
    }

    pub fn log_tail(&self) -> String {
        format!(
            "--- tikv ---\n{}--- tidb ---\n{}",
            self.tikv.log_tail(),
            self.tidb.log_tail()
        )
    }
}

/// 三个成员都按 TiDB 记：连接串与就绪探测只用到 TiDB 那一个，`endpoint` 是共用命名空间上 TiDB 的地址。
fn member(role: &str, endpoint: SocketAddrV4) -> Result<Container> {
    Ok(Container {
        kind: Kind::Tidb,
        name: format!("{}tidb-{role}-{}", super::PREFIX, support::random_hex(4)?),
        endpoint,
        password: String::new(),
        removed: false,
    })
}
