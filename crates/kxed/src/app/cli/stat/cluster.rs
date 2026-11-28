use super::super::builtin::BuiltinOutcome;
use super::aggregate;
use super::remote::{fetch, Target, NODE_BODY_LIMIT};
use crate::protocol::http::stat::ClusterStat;
use crate::AppErr;

/// 每个成员一份快照，成员数至多 `MAX_NODES`：上限按两者的乘积推导，单节点上限调大时这里跟着变。
const CLUSTER_BODY_LIMIT: usize = kxed_runtime::fabric::MAX_NODES * NODE_BODY_LIMIT;

/// 目标节点经集群内部通道向每个成员收集快照；成员不可寻址，行首写它的节点标识。
pub(super) async fn stat(target: &Target, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let collected = match &target.addr {
        Ok(addr) => fetch::<ClusterStat>(*addr, "/stat?cluster=1", CLUSTER_BODY_LIMIT).await,
        Err(error) => Err(error.clone()),
    };
    let nodes = match collected {
        Ok(cluster) => nodes_of(cluster),
        Err(error) => vec![(target.label.clone(), Err(error))],
    };
    aggregate::outcome(nodes, json)
}

/// 成员的 `stat` 与 `error` 都缺时记成没有快照，汇总照样把它算作没取到的节点。
pub(super) fn nodes_of(cluster: ClusterStat) -> Vec<aggregate::Node> {
    cluster
        .nodes
        .into_iter()
        .map(|node| {
            let stat = node
                .stat
                .ok_or_else(|| node.error.unwrap_or_else(|| "no snapshot".to_owned()));
            (node.node, stat)
        })
        .collect()
}
