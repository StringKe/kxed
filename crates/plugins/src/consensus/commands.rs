//! 共识插件内建运维命令。

use crate::consensus::config::ConsensusMode;
use crate::consensus::error::ConsensusError;
use crate::consensus::plugin::ConsensusCapability;
use crate::consensus::types::{ClusterStatus, NodeId, NodeRole};
use kxed_core::command::{Cell, Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

type StatusFn = Arc<dyn Fn() -> Option<ClusterStatus> + Send + Sync>;

/// 供非泛型运维命令读取当前共识节点运行状态与集群成员列表的只读桥接句柄。
#[derive(Clone)]
pub(crate) struct ConsensusStatusReader {
    mode: ConsensusMode,
    members: Vec<NodeId>,
    status_fn: StatusFn,
}

impl ConsensusStatusReader {
    pub(crate) fn new(
        mode: ConsensusMode,
        members: Vec<NodeId>,
        status_fn: impl Fn() -> Option<ClusterStatus> + Send + Sync + 'static,
    ) -> Self {
        Self {
            mode,
            members,
            status_fn: Arc::new(status_fn),
        }
    }

    fn mode(&self) -> ConsensusMode {
        self.mode
    }

    fn members(&self) -> &[NodeId] {
        &self.members
    }

    fn status(&self) -> Option<ClusterStatus> {
        (self.status_fn)()
    }
}

kxed_core::command_group!("consensus", "Inspect replicated consensus cluster status");

#[derive(Command)]
#[command(
    name = "consensus status",
    owners = [ConsensusCapability],
    about = "Show the local consensus node id, role, term, leader, commit/applied progress and cluster members"
)]
struct ConsensusStatus {}

impl Command for ConsensusStatus {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let reader = ctx.require_state::<ConsensusStatusReader>()?;
        let status = reader.status().ok_or(ConsensusError::NotStarted)?;
        Ok(status_record(reader.mode(), &status, reader.members()).into())
    }
}

fn status_record(mode: ConsensusMode, status: &ClusterStatus, members: &[NodeId]) -> Record {
    let member_cells: Vec<String> = members.iter().map(ToString::to_string).collect();
    Record::new()
        .field("node_id", status.node_id)
        .field("mode", mode_name(mode))
        .field("role", role_name(status.role))
        .field("term", status.current_term)
        .field("leader_id", Cell::opt(status.leader_id))
        .field("commit_index", status.commit_index)
        .field("last_applied", status.last_applied)
        .field("last_log_index", status.last_log_index)
        .field("last_snapshot_index", status.last_snapshot_index)
        .field("accepting_writes", status.accepting_writes)
        .field("members", Cell::List(member_cells))
}

const fn mode_name(mode: ConsensusMode) -> &'static str {
    match mode {
        ConsensusMode::Standalone => "standalone",
        ConsensusMode::Cluster => "cluster",
    }
}

const fn role_name(role: NodeRole) -> &'static str {
    match role {
        NodeRole::Standalone => "standalone",
        NodeRole::Follower => "follower",
        NodeRole::Candidate => "candidate",
        NodeRole::Leader => "leader",
    }
}

#[cfg(test)]
mod tests {
    use super::status_record;
    use crate::consensus::config::ConsensusMode;
    use crate::consensus::plugin::{ConsensusCapability, ConsensusPlugin};
    use crate::consensus::state_machine::KvStateMachine;
    use crate::consensus::types::{ClusterStatus, NodeRole};
    use kxed_core::command::{Output, command_groups, command_registrations};
    use kxed_core::plugin::Plugin;
    use serde_json::json;

    #[test]
    fn consensus_status_command_is_registered_for_consensus_capability_owner() {
        let groups = command_groups();
        assert!(groups.iter().any(|group| group.path == "consensus"));

        let registration = command_registrations()
            .into_iter()
            .find(|reg| reg.path == ["consensus", "status"])
            .expect("consensus status command is registered");
        let readers = ConsensusPlugin::<KvStateMachine>::embedded_plugins();
        assert!(registration.is_visible_to(&readers));
        assert!(
            readers
                .iter()
                .any(|id| *id == kxed_core::plugin::PluginId::of::<ConsensusCapability>())
        );
    }

    #[test]
    fn status_record_formats_node_progress_and_members() {
        let status = ClusterStatus {
            node_id: 2,
            role: NodeRole::Follower,
            current_term: 7,
            leader_id: Some(1),
            commit_index: 42,
            last_applied: 41,
            last_log_index: 43,
            last_snapshot_index: 20,
            accepting_writes: true,
        };
        let output = Output::from(status_record(ConsensusMode::Cluster, &status, &[1, 2, 3]));
        assert_eq!(
            output.to_json(),
            json!({
                "node_id": 2,
                "mode": "cluster",
                "role": "follower",
                "term": 7,
                "leader_id": 1,
                "commit_index": 42,
                "last_applied": 41,
                "last_log_index": 43,
                "last_snapshot_index": 20,
                "accepting_writes": true,
                "members": ["1", "2", "3"],
            })
        );
    }
}
