use super::binding::MountBatch;
use super::types::{
    alloc_runtime_id, EffectSlot, GenArena, MemoSlot, OwnerId, OwnerSlot, ReactiveLimits,
    RuntimeId, SignalSlot, SlotEntry, SlotId, Subscriber,
};
use smallvec::SmallVec;

pub struct LiveCounts {
    pub signals: usize,
    pub memos: usize,
    pub effects: usize,
    pub owners: usize,
    pub subscriber_edges: usize,
}

pub struct ScopedRuntime {
    pub(super) id: Option<RuntimeId>,
    pub(super) limits: ReactiveLimits,
    pub(super) signals: GenArena<SignalSlot>,
    pub(super) memos: GenArena<MemoSlot>,
    pub(super) effects: GenArena<EffectSlot>,
    pub(super) owners: GenArena<OwnerSlot>,
    pub(super) root_owner: Option<SlotId>,
    pub(super) current_owner: Option<SlotId>,
    pub(super) active_stack: Vec<Subscriber>,
    pub(super) batch_depth: u32,
    pub(super) dirty_effects: Vec<SlotId>,
    pub(super) pending_batch: MountBatch,
}

impl Default for ScopedRuntime {
    /// 零堆分配空占位，供 `RuntimeScopeGuard::enter` 的 `std::mem::take` 零开销置换。
    fn default() -> Self {
        Self {
            id: None,
            limits: ReactiveLimits::default(),
            signals: GenArena::default(),
            memos: GenArena::default(),
            effects: GenArena::default(),
            owners: GenArena::default(),
            root_owner: None,
            current_owner: None,
            active_stack: Vec::new(),
            batch_depth: 0,
            dirty_effects: Vec::new(),
            pending_batch: MountBatch::default(),
        }
    }
}

impl ScopedRuntime {
    pub fn new() -> Self {
        Self::with_limits(ReactiveLimits::default())
    }

    pub fn with_limits(limits: ReactiveLimits) -> Self {
        let mut owners = GenArena::with_capacity(8);
        let root = owners.insert(OwnerSlot {
            parent: None,
            children: SmallVec::new(),
            signals: SmallVec::new(),
            memos: SmallVec::new(),
            effects: SmallVec::new(),
            cleanups: Vec::new(),
        });
        Self {
            id: Some(alloc_runtime_id()),
            limits,
            signals: GenArena::with_capacity(16),
            memos: GenArena::with_capacity(4),
            effects: GenArena::with_capacity(16),
            owners,
            root_owner: Some(root),
            current_owner: Some(root),
            active_stack: Vec::with_capacity(4),
            batch_depth: 0,
            dirty_effects: Vec::new(),
            pending_batch: MountBatch::default(),
        }
    }

    #[inline]
    pub fn runtime_id(&self) -> RuntimeId {
        self.id.expect("ScopedRuntime placeholder used directly")
    }

    #[inline]
    pub fn root_owner(&self) -> OwnerId {
        OwnerId {
            runtime_id: self.runtime_id(),
            id: self.root_owner.expect("missing root owner"),
        }
    }

    #[inline]
    pub fn limits(&self) -> ReactiveLimits {
        self.limits
    }

    pub fn take_batch(&mut self) -> MountBatch {
        std::mem::take(&mut self.pending_batch)
    }

    pub fn live_counts(&self) -> LiveCounts {
        let mut subscriber_edges = 0usize;
        for entry in &self.signals.entries {
            if let SlotEntry::Occupied { value, .. } = entry {
                subscriber_edges += value.subscribers.len();
            }
        }
        LiveCounts {
            signals: self.signals.live_count(),
            memos: self.memos.live_count(),
            effects: self.effects.live_count(),
            owners: self.owners.live_count(),
            subscriber_edges,
        }
    }
}

// ============================================================================
