use super::GraphRoot;
use crate::capacity::{ByteLease, CapacityLease};
use crate::registry::{ErasedReducer, ErasedRunner};
use crate::{ChildKey, TaskId};
use bytes::Bytes;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ChildId {
    pub root: TaskId,
    pub ordinal: u32,
}

impl ChildId {
    pub fn context_id(self) -> TaskId {
        let mut bytes = *self.root.as_bytes();
        let ordinal = self.ordinal.to_be_bytes();
        for (target, source) in bytes[12..].iter_mut().zip(ordinal) {
            *target ^= source;
        }
        TaskId::from_bytes(bytes)
    }
}

pub(crate) enum MapperExecution {
    Mapped,
    Reducer(Box<dyn ErasedReducer>),
    MapError(Bytes),
    ResultTooLarge,
    Codec,
}

pub(crate) struct MapperJob {
    pub root: Arc<GraphRoot>,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
}

pub(crate) struct ReducerJob {
    pub root: Arc<GraphRoot>,
    pub reducer: Box<dyn ErasedReducer>,
}

pub(crate) struct ChildWork {
    pub id: ChildId,
    pub key: ChildKey,
    pub kind: u16,
    pub version: u32,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
    pub attempt: u32,
    pub result_limit: usize,
    pub _payload_lease: CapacityLease,
    pub result_lease: CapacityLease,
    pub graph_lease: ByteLease,
    pub root_lease: CapacityLease,
    pub in_flight: Option<OwnedSemaphorePermit>,
}
