//! 零 `unsafe`、跨页严格隔离、可任意嵌套重入、Panic 安全恢复的细粒度响应式运行时。
//!
//! 关键工程保证：
//! - **C1 跨页隔离**：每个 `ScopedRuntime` 分配全局唯一 `RuntimeId(NonZeroU64)`，所有 `Copy` 句柄携带 `RuntimeId`，
//!   跨页访问立即返回 `Err(RuntimeError::CrossRuntimeAccess)`。
//! - **C2 Panic 后 Memo 一致**：`RestoreSignalGuard::drop` 在 unwinding 归还值槽后自动将下游 `Memo`/`Effect` 标脏，
//!   恢复后读取 `Memo` 必然与 `Signal` 一致。
//! - **C3 Effect Panic 恢复**：`EffectRunGuard` / `MemoRunGuard` 在 unwinding 时完整归还回调并保留上游订阅边，
//!   后续更新继续正常触发。
//! - **树形 `Owner` 确定性零泄漏释放** + `ReactiveLimits` 硬配额保护。

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

fn alloc_runtime_id() -> RuntimeId {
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
    pub gen: u32,
}

enum SlotEntry<T> {
    Occupied { gen: u32, value: T },
    Vacant { gen: u32 },
}

struct GenArena<T> {
    entries: Vec<SlotEntry<T>>,
    free: Vec<u32>,
    live: usize,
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
    fn with_capacity(cap: usize) -> Self {
        Self {
            entries: Vec::with_capacity(cap),
            free: Vec::new(),
            live: 0,
        }
    }

    #[inline]
    fn insert(&mut self, value: T) -> SlotId {
        self.live += 1;
        if let Some(idx) = self.free.pop() {
            let gen = match self.entries[idx as usize] {
                SlotEntry::Vacant { gen } => gen,
                SlotEntry::Occupied { .. } => unreachable!("free list corrupted"),
            };
            self.entries[idx as usize] = SlotEntry::Occupied { gen, value };
            SlotId { index: idx, gen }
        } else {
            let index = self.entries.len() as u32;
            self.entries.push(SlotEntry::Occupied { gen: 0, value });
            SlotId { index, gen: 0 }
        }
    }

    #[inline]
    fn get(&self, id: SlotId) -> Option<&T> {
        match self.entries.get(id.index as usize)? {
            SlotEntry::Occupied { gen, value } if *gen == id.gen => Some(value),
            _ => None,
        }
    }

    #[inline]
    fn get_mut(&mut self, id: SlotId) -> Option<&mut T> {
        match self.entries.get_mut(id.index as usize)? {
            SlotEntry::Occupied { gen, value } if *gen == id.gen => Some(value),
            _ => None,
        }
    }

    #[inline]
    fn remove(&mut self, id: SlotId) -> Option<T> {
        let entry = self.entries.get_mut(id.index as usize)?;
        match entry {
            SlotEntry::Occupied { gen, .. } if *gen == id.gen => {
                let next_gen = gen.wrapping_add(1);
                let prev = std::mem::replace(entry, SlotEntry::Vacant { gen: next_gen });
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
    fn live_count(&self) -> usize {
        self.live
    }
}

/// 响应式信号句柄（`Copy + Send + Sync`，16 字节，无需手动 `.clone()`）。
#[derive(Debug)]
pub struct Signal<T> {
    runtime_id: RuntimeId,
    id: SlotId,
    _marker: PhantomData<fn() -> T>,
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
    runtime_id: RuntimeId,
    id: SlotId,
    _marker: PhantomData<fn() -> T>,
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
enum Subscriber {
    Effect(SlotId),
    Memo(SlotId),
}

// ============================================================================
// 3. MountBatch / MountOp / BindingTree
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MountOp {
    SetText {
        node_id: u32,
        text: String,
    },
    SetAttr {
        node_id: u32,
        name: String,
        value: Option<String>,
        force: bool,
    },
    ReplaceBranch {
        slot_id: u32,
        branch: u32,
        html: String,
    },
}

/// 批量合并后的增量更新队列：同一节点/属性的多次修改合并为最后一次值。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountBatch {
    pub ops: Vec<MountOp>,
}

impl MountBatch {
    pub fn push_coalesced(&mut self, op: MountOp) {
        match &op {
            MountOp::SetText { node_id, .. } => {
                if let Some(existing) = self
                    .ops
                    .iter_mut()
                    .rev()
                    .find(|o| matches!(o, MountOp::SetText { node_id: id, .. } if id == node_id))
                {
                    *existing = op;
                    return;
                }
            }
            MountOp::SetAttr { node_id, name, .. } => {
                if let Some(existing) = self.ops.iter_mut().rev().find(|o| {
                    matches!(
                        o,
                        MountOp::SetAttr { node_id: id, name: n, .. } if id == node_id && n == name
                    )
                }) {
                    *existing = op;
                    return;
                }
            }
            MountOp::ReplaceBranch { slot_id, .. } => {
                if let Some(existing) = self.ops.iter_mut().rev().find(|o| {
                    matches!(o, MountOp::ReplaceBranch { slot_id: id, .. } if id == slot_id)
                }) {
                    *existing = op;
                    return;
                }
            }
        }
        self.ops.push(op);
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }
}

/// 零装箱轻量绑定目标（用于断线重连无副作用全量快照重建）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingTarget {
    Text { node_id: u32, signal: SlotId },
    Attr { node_id: u32, signal: SlotId },
    Branch { slot_id: u32, owner: SlotId },
}

/// 不含静态字符串拷贝的轻量绑定树。
#[derive(Clone, Debug, Default)]
pub struct BindingTree {
    pub bindings: Vec<BindingTarget>,
}

impl BindingTree {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, target: BindingTarget) {
        self.bindings.push(target);
    }
}

// ============================================================================
// 4. ScopedRuntime（Per-Page 独占，全 Send，零分配 Default 占位）
// ============================================================================

struct SignalSlot {
    value: Option<Box<dyn Any + Send>>,
    subscribers: SmallVec<[Subscriber; 2]>,
}

type MemoComputeFn = Box<dyn FnMut() -> (Box<dyn Any + Send>, bool) + Send>;

struct MemoSlot {
    value: Option<Box<dyn Any + Send>>,
    dirty: bool,
    deps: SmallVec<[SlotId; 4]>,
    subscribers: SmallVec<[Subscriber; 2]>,
    compute: Option<MemoComputeFn>,
}

struct EffectSlot {
    deps: SmallVec<[SlotId; 4]>,
    callback: Option<Box<dyn FnMut() + Send>>,
}

struct OwnerSlot {
    parent: Option<SlotId>,
    children: SmallVec<[SlotId; 4]>,
    signals: SmallVec<[SlotId; 4]>,
    memos: SmallVec<[SlotId; 2]>,
    effects: SmallVec<[SlotId; 4]>,
    cleanups: Vec<Box<dyn FnOnce() + Send>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveCounts {
    pub signals: usize,
    pub memos: usize,
    pub effects: usize,
    pub owners: usize,
    pub subscriber_edges: usize,
}

pub struct ScopedRuntime {
    id: Option<RuntimeId>,
    limits: ReactiveLimits,
    signals: GenArena<SignalSlot>,
    memos: GenArena<MemoSlot>,
    effects: GenArena<EffectSlot>,
    owners: GenArena<OwnerSlot>,
    root_owner: Option<SlotId>,
    current_owner: Option<SlotId>,
    active_stack: Vec<Subscriber>,
    batch_depth: u32,
    dirty_effects: Vec<SlotId>,
    pending_batch: MountBatch,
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
// 5. Thread-Local 挂载与 RAII Drop Guards（!Send，严禁跨 .await）
// ============================================================================

thread_local! {
    static ACTIVE_RT: RefCell<Option<ScopedRuntime>> = const { RefCell::new(None) };
}

pub fn is_tls_empty() -> bool {
    ACTIVE_RT.with(|cell| cell.borrow().is_none())
}

struct RuntimeScopeGuard<'a> {
    target: &'a mut ScopedRuntime,
    _not_send: PhantomData<*const ()>,
}

impl<'a> RuntimeScopeGuard<'a> {
    fn enter(target: &'a mut ScopedRuntime) -> Self {
        assert!(
            target.id.is_some(),
            "cannot enter placeholder ScopedRuntime::default(); use ScopedRuntime::new()"
        );
        let owned = std::mem::take(target);
        ACTIVE_RT.with(|cell| {
            let mut slot = cell.borrow_mut();
            assert!(
                slot.is_none(),
                "nested PageCell runtime enter on the same thread is forbidden"
            );
            *slot = Some(owned);
        });
        Self {
            target,
            _not_send: PhantomData,
        }
    }
}

impl Drop for RuntimeScopeGuard<'_> {
    fn drop(&mut self) {
        ACTIVE_RT.with(|cell| {
            if let Some(rt) = cell.borrow_mut().take() {
                *self.target = rt;
            }
        });
    }
}

pub fn with_runtime<R>(page_rt: &mut ScopedRuntime, f: impl FnOnce() -> R) -> R {
    let _guard = RuntimeScopeGuard::enter(page_rt);
    f()
}

#[inline]
fn try_with_rt_mut<R>(f: impl FnOnce(&mut ScopedRuntime) -> R) -> Result<R, RuntimeError> {
    ACTIVE_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let rt = borrow.as_mut().ok_or(RuntimeError::NoActiveRuntime)?;
        Ok(f(rt))
    })
}

#[inline]
fn with_rt_mut<R>(f: impl FnOnce(&mut ScopedRuntime) -> R) -> R {
    try_with_rt_mut(f).expect("reactive API called outside PageCell with_runtime scope")
}

#[inline]
fn check_runtime_id(expected: RuntimeId, rt: &ScopedRuntime) -> Result<(), RuntimeError> {
    let active = rt.runtime_id();
    if expected != active {
        return Err(RuntimeError::CrossRuntimeAccess { expected, active });
    }
    Ok(())
}

struct RestoreSignalGuard {
    id: SlotId,
    boxed: Option<Box<dyn Any + Send>>,
    notified: bool,
}

impl Drop for RestoreSignalGuard {
    fn drop(&mut self) {
        if let Some(val) = self.boxed.take() {
            let subs = ACTIVE_RT.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        if let Some(slot) = rt.signals.get_mut(self.id) {
                            slot.value = Some(val);
                            if !self.notified {
                                return slot.subscribers.clone();
                            }
                        }
                    }
                }
                SmallVec::new()
            });
            if !self.notified && !subs.is_empty() {
                mark_subscribers_dirty(subs);
            }
        }
    }
}

struct EffectRunGuard {
    eid: SlotId,
    cb: Option<Box<dyn FnMut() + Send>>,
    old_deps: SmallVec<[SlotId; 4]>,
    succeeded: bool,
}

impl Drop for EffectRunGuard {
    fn drop(&mut self) {
        ACTIVE_RT.with(|cell| {
            if let Ok(mut borrow) = cell.try_borrow_mut() {
                if let Some(rt) = borrow.as_mut() {
                    rt.active_stack.pop();
                    if self.succeeded {
                        let new_deps = rt
                            .effects
                            .get(self.eid)
                            .map(|e| e.deps.clone())
                            .unwrap_or_default();
                        for old_dep in &self.old_deps {
                            if !new_deps.contains(old_dep) {
                                if let Some(sig) = rt.signals.get_mut(*old_dep) {
                                    sig.subscribers
                                        .retain(|s| *s != Subscriber::Effect(self.eid));
                                }
                            }
                        }
                    } else {
                        let old_deps = std::mem::take(&mut self.old_deps);
                        for dep in &old_deps {
                            if let Some(sig) = rt.signals.get_mut(*dep) {
                                if !sig.subscribers.contains(&Subscriber::Effect(self.eid)) {
                                    sig.subscribers.push(Subscriber::Effect(self.eid));
                                }
                            }
                        }
                        if let Some(eff) = rt.effects.get_mut(self.eid) {
                            for dep in old_deps {
                                if !eff.deps.contains(&dep) {
                                    eff.deps.push(dep);
                                }
                            }
                        }
                    }
                    if let Some(eff) = rt.effects.get_mut(self.eid) {
                        eff.callback = self.cb.take();
                    }
                }
            }
        });
    }
}

struct MemoRunGuard {
    mid: SlotId,
    compute: Option<MemoComputeFn>,
    old_deps: SmallVec<[SlotId; 4]>,
    succeeded: bool,
}

impl Drop for MemoRunGuard {
    fn drop(&mut self) {
        ACTIVE_RT.with(|cell| {
            if let Ok(mut borrow) = cell.try_borrow_mut() {
                if let Some(rt) = borrow.as_mut() {
                    rt.active_stack.pop();
                    if self.succeeded {
                        let new_deps = rt
                            .memos
                            .get(self.mid)
                            .map(|m| m.deps.clone())
                            .unwrap_or_default();
                        for old_dep in &self.old_deps {
                            if !new_deps.contains(old_dep) {
                                if let Some(sig) = rt.signals.get_mut(*old_dep) {
                                    sig.subscribers
                                        .retain(|s| *s != Subscriber::Memo(self.mid));
                                }
                            }
                        }
                    } else {
                        let old_deps = std::mem::take(&mut self.old_deps);
                        for dep in &old_deps {
                            if let Some(sig) = rt.signals.get_mut(*dep) {
                                if !sig.subscribers.contains(&Subscriber::Memo(self.mid)) {
                                    sig.subscribers.push(Subscriber::Memo(self.mid));
                                }
                            }
                        }
                        if let Some(m) = rt.memos.get_mut(self.mid) {
                            m.dirty = true;
                            for dep in old_deps {
                                if !m.deps.contains(&dep) {
                                    m.deps.push(dep);
                                }
                            }
                        }
                    }
                    if let Some(m) = rt.memos.get_mut(self.mid) {
                        m.compute = self.compute.take();
                    }
                }
            }
        });
    }
}

// ============================================================================
// 6. 公开响应式 API（Owner / Signal / Memo / Effect / batch / on_cleanup）
// ============================================================================

pub fn create_child_owner(parent: OwnerId) -> Result<OwnerId, RuntimeError> {
    try_with_rt_mut(|rt| {
        check_runtime_id(parent.runtime_id, rt)?;
        if rt.owners.live_count() >= rt.limits.max_owners {
            return Err(RuntimeError::QuotaExceeded {
                kind: "owners",
                limit: rt.limits.max_owners,
            });
        }
        let child_id = rt.owners.insert(OwnerSlot {
            parent: Some(parent.id),
            children: SmallVec::new(),
            signals: SmallVec::new(),
            memos: SmallVec::new(),
            effects: SmallVec::new(),
            cleanups: Vec::new(),
        });
        if let Some(p) = rt.owners.get_mut(parent.id) {
            p.children.push(child_id);
        }
        Ok(OwnerId {
            runtime_id: rt.runtime_id(),
            id: child_id,
        })
    })?
}

pub fn with_owner<R>(owner: OwnerId, f: impl FnOnce() -> R) -> Result<R, RuntimeError> {
    let prev = try_with_rt_mut(|rt| {
        check_runtime_id(owner.runtime_id, rt)?;
        if rt.owners.get(owner.id).is_none() {
            return Err(RuntimeError::Disposed);
        }
        let prev = rt.current_owner;
        rt.current_owner = Some(owner.id);
        Ok(prev)
    })??;

    struct RestoreOwnerGuard(Option<SlotId>);
    impl Drop for RestoreOwnerGuard {
        fn drop(&mut self) {
            ACTIVE_RT.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        rt.current_owner = self.0;
                    }
                }
            });
        }
    }
    let _guard = RestoreOwnerGuard(prev);
    Ok(f())
}

pub fn on_cleanup(f: impl FnOnce() + Send + 'static) {
    with_rt_mut(|rt| {
        if let Some(own_id) = rt.current_owner {
            if let Some(own) = rt.owners.get_mut(own_id) {
                own.cleanups.push(Box::new(f));
            }
        }
    });
}

pub fn dispose_owner(owner: OwnerId) -> Result<(), RuntimeError> {
    let cleanups = try_with_rt_mut(|rt| {
        check_runtime_id(owner.runtime_id, rt)?;
        let mut cleanups = Vec::new();
        dispose_owner_inner(rt, owner.id, &mut cleanups);
        Ok(cleanups)
    })??;
    // 在无外层 TLS 借用时执行用户 cleanup 回调
    for cb in cleanups {
        cb();
    }
    Ok(())
}

fn dispose_owner_inner(
    rt: &mut ScopedRuntime,
    owner_id: SlotId,
    cleanups: &mut Vec<Box<dyn FnOnce() + Send>>,
) {
    let Some(cell) = rt.owners.remove(owner_id) else {
        return;
    };
    if let Some(parent_id) = cell.parent {
        if let Some(p) = rt.owners.get_mut(parent_id) {
            p.children.retain(|c| *c != owner_id);
        }
    }
    for child in cell.children {
        dispose_owner_inner(rt, child, cleanups);
    }
    cleanups.extend(cell.cleanups);
    for eid in cell.effects {
        if let Some(eff) = rt.effects.remove(eid) {
            for dep in eff.deps {
                if let Some(sig) = rt.signals.get_mut(dep) {
                    sig.subscribers.retain(|s| *s != Subscriber::Effect(eid));
                }
            }
        }
    }
    for mid in cell.memos {
        if let Some(m) = rt.memos.remove(mid) {
            for dep in m.deps {
                if let Some(sig) = rt.signals.get_mut(dep) {
                    sig.subscribers.retain(|s| *s != Subscriber::Memo(mid));
                }
            }
        }
    }
    for sid in cell.signals {
        rt.signals.remove(sid);
    }
}

pub fn try_signal<T: Send + 'static>(initial: T) -> Result<Signal<T>, RuntimeError> {
    try_with_rt_mut(|rt| {
        if rt.signals.live_count() >= rt.limits.max_signals {
            return Err(RuntimeError::QuotaExceeded {
                kind: "signals",
                limit: rt.limits.max_signals,
            });
        }
        let runtime_id = rt.runtime_id();
        let id = rt.signals.insert(SignalSlot {
            value: Some(Box::new(initial)),
            subscribers: SmallVec::new(),
        });
        if let Some(own_id) = rt.current_owner {
            if let Some(own) = rt.owners.get_mut(own_id) {
                own.signals.push(id);
            }
        }
        Ok(Signal {
            runtime_id,
            id,
            _marker: PhantomData,
        })
    })?
}

pub fn signal<T: Send + 'static>(initial: T) -> Signal<T> {
    try_signal(initial).unwrap_or_else(|e| panic!("signal() failed: {e}"))
}

pub fn try_memo<T, F>(mut f: F) -> Result<Memo<T>, RuntimeError>
where
    T: Clone + PartialEq + Send + 'static,
    F: FnMut() -> T + Send + 'static,
{
    let (runtime_id, id) = try_with_rt_mut(|rt| {
        if rt.memos.live_count() >= rt.limits.max_memos {
            return Err(RuntimeError::QuotaExceeded {
                kind: "memos",
                limit: rt.limits.max_memos,
            });
        }
        let rid = rt.runtime_id();
        let id = rt.memos.insert(MemoSlot {
            value: None,
            dirty: true,
            deps: SmallVec::new(),
            subscribers: SmallVec::new(),
            compute: None,
        });
        if let Some(own_id) = rt.current_owner {
            if let Some(own) = rt.owners.get_mut(own_id) {
                own.memos.push(id);
            }
        }
        Ok((rid, id))
    })??;

    let mut prev_val: Option<T> = None;
    let wrapper: MemoComputeFn = Box::new(move || {
        let next = f();
        let changed = prev_val.as_ref() != Some(&next);
        prev_val = Some(next.clone());
        (Box::new(next) as Box<dyn Any + Send>, changed)
    });
    with_rt_mut(|rt| {
        if let Some(slot) = rt.memos.get_mut(id) {
            slot.compute = Some(wrapper);
        }
    });
    recompute_memo(id);
    Ok(Memo {
        runtime_id,
        id,
        _marker: PhantomData,
    })
}

pub fn memo<T, F>(f: F) -> Memo<T>
where
    T: Clone + PartialEq + Send + 'static,
    F: FnMut() -> T + Send + 'static,
{
    try_memo(f).unwrap_or_else(|e| panic!("memo() failed: {e}"))
}

pub fn try_effect<F>(f: F) -> Result<EffectId, RuntimeError>
where
    F: FnMut() + Send + 'static,
{
    let (runtime_id, id) = try_with_rt_mut(|rt| {
        if rt.effects.live_count() >= rt.limits.max_effects {
            return Err(RuntimeError::QuotaExceeded {
                kind: "effects",
                limit: rt.limits.max_effects,
            });
        }
        let rid = rt.runtime_id();
        let id = rt.effects.insert(EffectSlot {
            deps: SmallVec::new(),
            callback: Some(Box::new(f)),
        });
        if let Some(own_id) = rt.current_owner {
            if let Some(own) = rt.owners.get_mut(own_id) {
                own.effects.push(id);
            }
        }
        Ok((rid, id))
    })??;
    run_effect(id);
    Ok(EffectId { runtime_id, id })
}

pub fn effect<F>(f: F) -> EffectId
where
    F: FnMut() + Send + 'static,
{
    try_effect(f).unwrap_or_else(|e| panic!("effect() failed: {e}"))
}

pub fn emit_op(op: MountOp) {
    with_rt_mut(|rt| rt.pending_batch.push_coalesced(op));
}

pub fn batch<R>(f: impl FnOnce() -> R) -> (R, MountBatch) {
    with_rt_mut(|rt| rt.batch_depth += 1);
    struct BatchDepthGuard;
    impl Drop for BatchDepthGuard {
        fn drop(&mut self) {
            ACTIVE_RT.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        rt.batch_depth = rt.batch_depth.saturating_sub(1);
                    }
                }
            });
        }
    }
    let guard = BatchDepthGuard;
    let res = f();
    drop(guard);

    let should_flush = with_rt_mut(|rt| rt.batch_depth == 0);
    if should_flush {
        flush_dirty_effects();
        let out = with_rt_mut(|rt| std::mem::take(&mut rt.pending_batch));
        (res, out)
    } else {
        (res, MountBatch::default())
    }
}

impl<T: Clone + Send + 'static> Signal<T> {
    #[inline]
    pub fn try_get(self) -> Result<T, RuntimeError> {
        try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            let slot = rt.signals.get(self.id).ok_or(RuntimeError::Disposed)?;
            if slot.value.is_none() {
                return Err(RuntimeError::ReentrantSelfAccess);
            }
            record_dep(rt, self.id);
            let slot = rt.signals.get(self.id).unwrap();
            slot.value
                .as_ref()
                .unwrap()
                .downcast_ref::<T>()
                .cloned()
                .ok_or(RuntimeError::TypeMismatch)
        })?
    }

    #[inline]
    pub fn get(self) -> T {
        self.try_get()
            .unwrap_or_else(|e| panic!("Signal::get failed: {e}"))
    }

    #[inline]
    pub fn try_get_untracked(self) -> Result<T, RuntimeError> {
        try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            let slot = rt.signals.get(self.id).ok_or(RuntimeError::Disposed)?;
            let boxed = slot
                .value
                .as_ref()
                .ok_or(RuntimeError::ReentrantSelfAccess)?;
            boxed
                .downcast_ref::<T>()
                .cloned()
                .ok_or(RuntimeError::TypeMismatch)
        })?
    }
}

impl<T: PartialEq + Send + 'static> Signal<T> {
    #[inline]
    pub fn try_set(self, new_val: T) -> Result<bool, RuntimeError> {
        let (changed, has_pending_dirty) = try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            let slot = rt.signals.get_mut(self.id).ok_or(RuntimeError::Disposed)?;
            let boxed = slot
                .value
                .as_mut()
                .ok_or(RuntimeError::ReentrantSelfAccess)?;
            let cur = boxed
                .downcast_mut::<T>()
                .ok_or(RuntimeError::TypeMismatch)?;
            if *cur == new_val {
                let pending = rt.batch_depth == 0 && !rt.dirty_effects.is_empty();
                return Ok((false, pending));
            }
            *cur = new_val;
            Ok((true, false))
        })??;
        if changed {
            notify_signal(self.id);
        } else if has_pending_dirty {
            flush_dirty_effects();
        }
        Ok(changed)
    }

    #[inline]
    pub fn set(self, new_val: T) -> bool {
        self.try_set(new_val)
            .unwrap_or_else(|e| panic!("Signal::set failed: {e}"))
    }
}

impl<T: Send + 'static> Signal<T> {
    #[inline]
    pub fn try_update<R>(self, f: impl FnOnce(&mut T) -> R) -> Result<R, RuntimeError> {
        let boxed = try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            let slot = rt.signals.get_mut(self.id).ok_or(RuntimeError::Disposed)?;
            slot.value.take().ok_or(RuntimeError::ReentrantSelfAccess)
        })??;

        let mut guard = RestoreSignalGuard {
            id: self.id,
            boxed: Some(boxed),
            notified: false,
        };
        let val_ref = guard
            .boxed
            .as_mut()
            .unwrap()
            .downcast_mut::<T>()
            .ok_or(RuntimeError::TypeMismatch)?;
        let res = f(val_ref);

        guard.notified = true;
        drop(guard);
        notify_signal(self.id);
        Ok(res)
    }

    #[inline]
    pub fn update<R>(self, f: impl FnOnce(&mut T) -> R) -> R {
        self.try_update(f)
            .unwrap_or_else(|e| panic!("Signal::update failed: {e}"))
    }
}

impl<T: Clone + Send + 'static> Memo<T> {
    pub fn try_get(self) -> Result<T, RuntimeError> {
        let need_recompute = try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            let active = rt.active_stack.last().copied();
            let slot = rt.memos.get_mut(self.id).ok_or(RuntimeError::Disposed)?;
            if let Some(sub) = active {
                if !slot.subscribers.contains(&sub) {
                    slot.subscribers.push(sub);
                }
            }
            Ok(slot.dirty || slot.value.is_none())
        })??;
        if need_recompute {
            recompute_memo(self.id);
        }
        try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            if let Some(&active) = rt.active_stack.last() {
                if let Some(m) = rt.memos.get_mut(self.id) {
                    if !m.subscribers.contains(&active) {
                        m.subscribers.push(active);
                    }
                }
            }
            rt.memos
                .get(self.id)
                .ok_or(RuntimeError::Disposed)?
                .value
                .as_ref()
                .ok_or(RuntimeError::Disposed)?
                .downcast_ref::<T>()
                .cloned()
                .ok_or(RuntimeError::TypeMismatch)
        })?
    }

    pub fn get(self) -> T {
        self.try_get()
            .unwrap_or_else(|e| panic!("Memo::get failed: {e}"))
    }
}

fn record_dep(rt: &mut ScopedRuntime, sig_id: SlotId) {
    let Some(&active) = rt.active_stack.last() else {
        return;
    };
    if let Some(sig) = rt.signals.get_mut(sig_id) {
        if !sig.subscribers.contains(&active) {
            sig.subscribers.push(active);
        }
    }
    match active {
        Subscriber::Effect(eid) => {
            if let Some(eff) = rt.effects.get_mut(eid) {
                if !eff.deps.contains(&sig_id) {
                    eff.deps.push(sig_id);
                }
            }
        }
        Subscriber::Memo(mid) => {
            if let Some(m) = rt.memos.get_mut(mid) {
                if !m.deps.contains(&sig_id) {
                    m.deps.push(sig_id);
                }
            }
        }
    }
}

fn notify_signal(sig_id: SlotId) {
    let subs = with_rt_mut(|rt| {
        rt.signals
            .get(sig_id)
            .map(|s| s.subscribers.clone())
            .unwrap_or_default()
    });
    mark_subscribers_dirty(subs);
    let should_flush = with_rt_mut(|rt| rt.batch_depth == 0);
    if should_flush {
        flush_dirty_effects();
    }
}

fn mark_subscribers_dirty(subs: SmallVec<[Subscriber; 2]>) {
    let mut stack: Vec<Subscriber> = subs.into_iter().collect();
    let mut visited_memos: SmallVec<[SlotId; 8]> = SmallVec::new();
    while let Some(sub) = stack.pop() {
        match sub {
            Subscriber::Effect(eid) => {
                with_rt_mut(|rt| {
                    if !rt.dirty_effects.contains(&eid) {
                        rt.dirty_effects.push(eid);
                    }
                });
            }
            Subscriber::Memo(mid) => {
                if visited_memos.contains(&mid) {
                    continue;
                }
                visited_memos.push(mid);
                let downstream = with_rt_mut(|rt| {
                    if let Some(m) = rt.memos.get_mut(mid) {
                        m.dirty = true;
                        return m.subscribers.clone();
                    }
                    SmallVec::new()
                });
                stack.extend(downstream);
            }
        }
    }
}

fn recompute_memo(mid: SlotId) {
    let (old_deps, compute) = with_rt_mut(|rt| {
        let Some(m) = rt.memos.get_mut(mid) else {
            return (SmallVec::new(), None);
        };
        let old_deps = std::mem::take(&mut m.deps);
        let cb = m.compute.take();
        rt.active_stack.push(Subscriber::Memo(mid));
        (old_deps, cb)
    });
    if compute.is_none() {
        with_rt_mut(|rt| {
            rt.active_stack.pop();
        });
        return;
    }

    let mut guard = MemoRunGuard {
        mid,
        compute,
        old_deps,
        succeeded: false,
    };
    let (new_val, _changed) = (guard.compute.as_mut().unwrap())();
    with_rt_mut(|rt| {
        if let Some(m) = rt.memos.get_mut(mid) {
            m.value = Some(new_val);
            m.dirty = false;
        }
    });
    guard.succeeded = true;
    drop(guard);
}

fn run_effect(eid: SlotId) {
    let (old_deps, cb) = with_rt_mut(|rt| {
        let Some(eff) = rt.effects.get_mut(eid) else {
            return (SmallVec::new(), None);
        };
        let old_deps = std::mem::take(&mut eff.deps);
        let cb = eff.callback.take();
        rt.active_stack.push(Subscriber::Effect(eid));
        (old_deps, cb)
    });
    if cb.is_none() {
        with_rt_mut(|rt| {
            rt.active_stack.pop();
        });
        return;
    }

    let mut guard = EffectRunGuard {
        eid,
        cb,
        old_deps,
        succeeded: false,
    };
    (guard.cb.as_mut().unwrap())();
    guard.succeeded = true;
    drop(guard);
}

fn flush_dirty_effects() {
    while let Some(eid) = with_rt_mut(|rt| {
        if rt.dirty_effects.is_empty() {
            None
        } else {
            Some(rt.dirty_effects.remove(0))
        }
    }) {
        run_effect(eid);
    }
}
