mod bind_race;
mod bindings;
mod clock;
mod disconnect;
mod final_snapshot;
mod frame_retry;
mod frames;
mod identity;
mod orphans;
mod peer_wire;
mod preemption;
mod preemptor_departure;
mod publication;
mod queries;
mod reconcile;
mod recovery;
mod sink_close;
mod snapshot_preemption;
mod snapshot_sweep;
mod snapshots;
mod support;
mod topic_members;
mod topic_members_wire;
mod tracking;
mod tracking_cluster;
mod tracking_concurrency;
mod tracking_wire;
mod wire_golden;

use support::{
    before_full_sync, boot_network_presence, boot_network_presence_without_reconcile,
    wait_pair_ready,
};

use super::*;
use crate::fabric::{
    AckError, AskHandlerError, ConnId, CountingHandler, Dest, Envelope, FabricHandle,
    FabricSettings, InboundMode, MailboxHandler, NodeId, Reject, Uid, KIND_CONNECTION_PUSH,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, MAX_PAYLOAD,
};
use crate::presence::types::{Evict, Put, SyncFrame, PRESENCE_TOPIC};
use bytes::Bytes;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::mpsc;
