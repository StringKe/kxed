//! NextLc 阶段的通知 relay：节点 0 是 HEAD，节点 2 是 `LC_VERSION` 加一的 image，两个方向的跨版本 relay 帧都被接收方拒收并计数，本机页面不受影响。判据与 `fly-cluster notify-relay` 是同一组。

use super::super::cluster::Cluster;
use crate::fly_cluster::notify::probe::{cross_version_drop, Node};
use anyhow::{bail, Result};

pub(super) fn both_directions(cluster: &Cluster, password: &str) -> Result<()> {
    let node = |index: usize| Node {
        http: cluster.nodes[index].http,
        management: cluster.nodes[index].management,
    };
    let (head, next) = (node(0), node(2));
    // 两个方向互相独立，一个失败不遮蔽另一个。
    let head_receives = cross_version_drop(head, next, password, "next-lc-to-head");
    let next_receives = cross_version_drop(next, head, password, "head-to-next-lc");
    match (head_receives, next_receives) {
        (Err(first), Err(second)) => bail!("{first:#}; {second:#}"),
        (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
        (Ok(first), Ok(second)) => {
            println!(
                "upgrade-mix fly next-lc relay: both directions rejected and counted, senders returned in {}ms and {}ms, local pages active",
                first.as_millis(),
                second.as_millis()
            );
            Ok(())
        }
    }
}
