use smallvec::SmallVec;
use std::any::Any;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn alloc_runtime_id() -> RuntimeId {
    let raw = NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed);
    RuntimeId(NonZeroU64::new(raw).expect("RuntimeId overflow"))
}

// ============================================================================
// 1. 基础标识、错误与配额
// ============================================================================

/// 全局单调唯一的页面运行时 ID（用于 C1 跨页句柄隔离）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RuntimeId(pub NonZeroU64);

/// 响应式运行时错误类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeError {
    NoActiveRuntime,
    CrossRuntimeAccess {
        expected: RuntimeId,
        active: RuntimeId,
    },
    Disposed,
    ReentrantSelfAccess,
    QuotaExceeded {
        kind: &'static str,
        limit: usize,
    },
    TypeMismatch,
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoActiveRuntime => f.write_str("reactive API called outside with_runtime scope"),
            Self::CrossRuntimeAccess { expected, active } => write!(
                f,
                "cross-runtime handle access denied (expected {:?}, active {:?})",
                expected.0, active.0
            ),
            Self::Disposed => f.write_str("reactive handle has been disposed"),
            Self::ReentrantSelfAccess => {
                f.write_str("reentrant access to the exact same signal currently being mutated")
            }
            Self::QuotaExceeded { kind, limit } => {
                write!(f, "reactive {kind} quota exceeded (limit={limit})")
            }
            Self::TypeMismatch => f.write_str("reactive signal type mismatch"),
        }
    }
}

impl std::error::Error for RuntimeError {}

/// 单页响应式对象数量硬配额（防止恶意或失控页面耗尽服务端内存）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactiveLimits {
    pub max_signals: usize,
    pub max_memos: usize,
    pub max_effects: usize,
    pub max_owners: usize,
}

impl Default for ReactiveLimits {
    fn default() -> Self {
        Self {
            max_signals: 4_096,
            max_memos: 1_024,
            max_effects: 4_096,
            max_owners: 2_048,
        }
    }
}

// ============================================================================
// 2. 零 unsafe 代际 Arena 与 Copy 句柄
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId {
    pub index: u32,
    pub generation: u32,
}

pub(super) enum SlotEntry<T> {
    Occupied { generation: u32, value: T },
    Vacant { generation: u32 },
}

pub(super) struct GenArena<T> {
    pub(super) entries: Vec<SlotEntry<T>>,
    pub(super) free: Vec<u32>,
    pub(super) live: usize,
}

impl<T> Default for GenArena<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }
}

impl<T> GenArena<T> {
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self {
            entries: Vec::with_capacity(cap),
            free: Vec::new(),
            live: 0,
        }
    }

    #[inline]
    pub(super) fn insert(&mut self, value: T) -> SlotId {
        self.live += 1;
        if let Some(idx) = self.free.pop() {
            let generation = match self.entries[idx as usize] {
                SlotEntry::Vacant { generation } => generation,
                SlotEntry::Occupied { .. } => unreachable!("free list corrupted"),
            };
            self.entries[idx as usize] = SlotEntry::Occupied { generation, value };
            SlotId {
                index: idx,
                generation,
            }
        } else {
            let index = self.entries.len() as u32;
            self.entries.push(SlotEntry::Occupied {
                generation: 0,
                value,
            });
            SlotId {
                index,
                generation: 0,
            }
        }
    }

    #[inline]
    pub(super) fn get(&self, id: SlotId) -> Option<&T> {
        match self.entries.get(id.index as usize)? {
            SlotEntry::Occupied { generation, value } if *generation == id.generation => {
                Some(value)
            }
            _ => None,
        }
    }

    #[inline]
    pub(super) fn get_mut(&mut self, id: SlotId) -> Option<&mut T> {
        match self.entries.get_mut(id.index as usize)? {
            SlotEntry::Occupied { generation, value } if *generation == id.generation => {
                Some(value)
            }
            _ => None,
        }
    }

    #[inline]
    pub(super) fn remove(&mut self, id: SlotId) -> Option<T> {
        let entry = self.entries.get_mut(id.index as usize)?;
        match entry {
            SlotEntry::Occupied { generation, .. } if *generation == id.generation => {
                let next_gen = generation.wrapping_add(1);
                let prev = std::mem::replace(
                    entry,
                    SlotEntry::Vacant {
                        generation: next_gen,
                    },
                );
                self.free.push(id.index);
                self.live -= 1;
                match prev {
                    SlotEntry::Occupied { value, .. } => Some(value),
                    SlotEntry::Vacant { .. } => unreachable!(),
                }
            }
            _ => None,
        }
    }

    #[inline]
    pub(super) fn live_count(&self) -> usize {
        self.live
    }
}

/// 响应式信号句柄（`Copy + Send + Sync`，16 字节，无需手动 `.clone()`）。
#[derive(Debug)]
pub struct Signal<T> {
    pub(super) runtime_id: RuntimeId,
    pub(super) id: SlotId,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}
impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.runtime_id == other.runtime_id && self.id == other.id
    }
}
impl<T> Eq for Signal<T> {}

impl<T> Signal<T> {
    #[inline]
    pub fn runtime_id(self) -> RuntimeId {
        self.runtime_id
    }

    #[inline]
    pub fn slot_id(self) -> SlotId {
        self.id
    }
}

/// 派生缓存信号句柄（`Copy + Send + Sync`）。
#[derive(Debug)]
pub struct Memo<T> {
    pub(super) runtime_id: RuntimeId,
    pub(super) id: SlotId,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Memo<T> {}
impl<T> PartialEq for Memo<T> {
    fn eq(&self, other: &Self) -> bool {
        self.runtime_id == other.runtime_id && self.id == other.id
    }
}
impl<T> Eq for Memo<T> {}

impl<T> Memo<T> {
    #[inline]
    pub fn runtime_id(self) -> RuntimeId {
        self.runtime_id
    }

    #[inline]
    pub fn slot_id(self) -> SlotId {
        self.id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OwnerId {
    pub runtime_id: RuntimeId,
    pub id: SlotId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectId {
    pub runtime_id: RuntimeId,
    pub id: SlotId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Subscriber {
    Effect(SlotId),
    Memo(SlotId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Dep {
    Signal(SlotId),
    Memo(SlotId),
}

// ============================================================================
// 3. MountBatch / MountOp / BindingTree
// ============================================================================

pub(super) struct SignalSlot {
    pub(super) value: Option<Box<dyn Any + Send>>,
    pub(super) subscribers: SmallVec<[Subscriber; 2]>,
}

pub(super) type MemoComputeFn = Box<dyn FnMut() -> (Box<dyn Any + Send>, bool) + Send>;

pub(super) struct MemoSlot {
    pub(super) value: Option<Box<dyn Any + Send>>,
    pub(super) dirty: bool,
    pub(super) deps: SmallVec<[Dep; 4]>,
    pub(super) subscribers: SmallVec<[Subscriber; 2]>,
    pub(super) compute: Option<MemoComputeFn>,
}

pub(super) struct EffectSlot {
    pub(super) deps: SmallVec<[Dep; 4]>,
    pub(super) callback: Option<Box<dyn FnMut() + Send>>,
}

pub(super) struct OwnerSlot {
    pub(super) parent: Option<SlotId>,
    pub(super) children: SmallVec<[SlotId; 4]>,
    pub(super) signals: SmallVec<[SlotId; 4]>,
    pub(super) memos: SmallVec<[SlotId; 2]>,
    pub(super) effects: SmallVec<[SlotId; 4]>,
    pub(super) cleanups: Vec<Box<dyn FnOnce() + Send>>,
}
