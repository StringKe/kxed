use super::super::builtin::BuiltinOutcome;
use super::aggregate;
use super::remote::{fetch, Target};
use crate::protocol::http::stat::ClusterStat;
use crate::AppErr;

/// 32 个成员的快照连同 plugin 段落，留足余量。
const CLUSTER_BODY_LIMIT: usize = 16 << 20;

/// 目标节点经集群内部通道向每个成员收集快照；成员不可寻址，行首写它的节点标识。
pub(super) async fn stat(target: &Target, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let collected = match &target.addr {
        Ok(addr) => fetch::<ClusterStat>(*addr, "/stat?cluster=1", CLUSTER_BODY_LIMIT).await,
        Err(error) => Err(error.clone()),
    };
    let nodes = match collected {
        Ok(cluster) => cluster
            .nodes
            .into_iter()
            .map(|node| {
                let stat = node
                    .stat
                    .ok_or_else(|| node.error.unwrap_or_else(|| "no snapshot".to_owned()));
                (node.node, stat)
            })
            .collect(),
        Err(error) => vec![(target.label.clone(), Err(error))],
    };
    aggregate::outcome(nodes, json)
}
