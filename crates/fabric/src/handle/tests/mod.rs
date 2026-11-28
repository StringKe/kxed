use super::*;
use crate::auth::HandshakeRole;
use crate::codec::{encode_wire, Frame};
use crate::config::{FabricConfigError, FabricSettings};
use crate::membership::{LivePeer, LivePeerSnapshot};
use crate::session::{confirm_admission, exchange_hello, CloseReason, PeerHello};
use crate::sync::atomic::AtomicU64;
use crate::types::{
    AckError, AskError, AskHandlerError, Dest, Envelope, InboundMode, ReplyParts, TopicId,
    ASK_SLOTS, FABRIC_TASK_SLOTS, HANDLER_PANIC_PAYLOAD, KIND_BROADCAST, KIND_CONNECTION_PUSH,
    KIND_CRON_SEEN, KIND_RESIDENT_CALL, KIND_TASK_EXECUTE, KIND_TASK_ROOT_ADMIT, MAX_NODES,
};
use crate::TaskAdmissionGates;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::time::Instant;
use support::*;
use tokio::net::{TcpListener, TcpStream};

#[cfg(unix)]
mod accept_backoff;
mod admission;
mod ask_cancel;
mod ask_lanes;
mod boot_validation;
mod closed_backlog;
mod cluster_consistent;
mod cron_placement;
mod departure;
mod dial_backoff;
mod execution;
mod inbound_overflow;
mod indirect_partition;
mod interrupted;
mod lifecycle;
mod membership;
mod mesh_contract;
mod multicast_discovery;
mod network;
mod peak_departure;
mod placement;
mod psk_cluster;
mod psk_rotation;
mod quorum;
mod scheduling_exclusion;
mod seed_refresh;
mod settlement;
mod shutdown_outcome;
mod silence;
mod support;
mod task_failure;
mod task_transport;
mod topic_fanout;
mod unbounded_deadline;
mod user_convergence;
mod user_fanout_limits;
mod user_routing;
mod wire_shapes;
mod work_intake;
