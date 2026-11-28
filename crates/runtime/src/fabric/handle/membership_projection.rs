use super::{Inner, NodeTargets};
use crate::fabric::membership::LivePeer;
use crate::fabric::session::PeerHello;
use crate::fabric::types::{NodeId, ProcessCapabilities, MAX_NODES};
use crate::fabric::TaskAdmissionGates;
use std::collections::HashMap;

pub(super) struct MembershipProjection {
    pub(super) peers: HashMap<NodeId, LivePeer>,
    task_executors: NodeTargets,
    task_schedulers: NodeTargets,
}

impl MembershipProjection {
    pub(super) fn empty() -> Self {
        Self::from_peers(HashMap::new())
    }

    pub(super) fn from_peers(peers: HashMap<NodeId, LivePeer>) -> Self {
        let mut task_executors = NodeTargets::new();
        let mut task_schedulers = NodeTargets::new();
        for peer in peers.values().filter(|peer| {
            peer.accepting && peer.task_gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
        }) {
            if peer.work_intake
                && peer
                    .capabilities
                    .contains(ProcessCapabilities::TASK_EXECUTION)
            {
                task_executors.push(peer.id);
            }
            if peer
                .capabilities
                .contains(ProcessCapabilities::TASK_SCHEDULING)
            {
                task_schedulers.push(peer.id);
            }
        }
        task_executors.sort();
        task_schedulers.sort();
        Self {
            peers,
            task_executors,
            task_schedulers,
        }
    }

    pub(super) fn eligible(&self, required: ProcessCapabilities) -> &[NodeId] {
        if required == ProcessCapabilities::TASK_EXECUTION {
            self.task_executors.as_slice()
        } else if required == ProcessCapabilities::TASK_SCHEDULING {
            self.task_schedulers.as_slice()
        } else {
            &[]
        }
    }
}

impl std::ops::Deref for MembershipProjection {
    type Target = HashMap<NodeId, LivePeer>;

    fn deref(&self) -> &Self::Target {
        &self.peers
    }
}

pub(super) fn allowed_peers(local: NodeId, peers: &[LivePeer]) -> Vec<LivePeer> {
    let mut smallest = Vec::<&LivePeer>::with_capacity(MAX_NODES + 1);
    for peer in peers.iter().filter(|peer| peer.id != local) {
        match smallest.binary_search_by_key(&peer.id, |candidate| candidate.id) {
            Ok(index) if peer.generation > smallest[index].generation => smallest[index] = peer,
            Ok(_) => {}
            Err(index) if index < MAX_NODES => {
                smallest.insert(index, peer);
                if smallest.len() > MAX_NODES {
                    smallest.pop();
                }
            }
            Err(_) => {}
        }
    }
    if smallest.partition_point(|peer| peer.id < local) >= MAX_NODES {
        return Vec::new();
    }
    smallest.truncate(MAX_NODES - 1);
    smallest.into_iter().cloned().collect()
}

pub(super) fn peer_is_current_and_allowed(inner: &Inner, hello: PeerHello) -> bool {
    if hello.node == inner.local_id {
        return false;
    }
    inner
        .members
        .load()
        .get(&hello.node)
        .map(|peer| peer.generation == hello.generation && peer.capabilities == hello.capabilities)
        .unwrap_or(false)
}
