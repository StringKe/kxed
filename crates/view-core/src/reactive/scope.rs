use super::handles::mark_subscribers_dirty;
use super::runtime::ScopedRuntime;
use super::types::{MemoComputeFn, RuntimeError, RuntimeId, SlotId, Subscriber};
use smallvec::SmallVec;
use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;

thread_local! {
    pub(super) static ACTIVE_RT: RefCell<Option<ScopedRuntime>> = const { RefCell::new(None) };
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
pub(super) fn try_with_rt_mut<R>(
    f: impl FnOnce(&mut ScopedRuntime) -> R,
) -> Result<R, RuntimeError> {
    ACTIVE_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let rt = borrow.as_mut().ok_or(RuntimeError::NoActiveRuntime)?;
        Ok(f(rt))
    })
}

#[inline]
pub(super) fn with_rt_mut<R>(f: impl FnOnce(&mut ScopedRuntime) -> R) -> R {
    try_with_rt_mut(f).expect("reactive API called outside PageCell with_runtime scope")
}

#[inline]
pub(super) fn check_runtime_id(
    expected: RuntimeId,
    rt: &ScopedRuntime,
) -> Result<(), RuntimeError> {
    let active = rt.runtime_id();
    if expected != active {
        return Err(RuntimeError::CrossRuntimeAccess { expected, active });
    }
    Ok(())
}

pub(super) struct RestoreSignalGuard {
    pub(super) id: SlotId,
    pub(super) boxed: Option<Box<dyn Any + Send>>,
    pub(super) notified: bool,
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

pub(super) struct EffectRunGuard {
    pub(super) eid: SlotId,
    pub(super) cb: Option<Box<dyn FnMut() + Send>>,
    pub(super) old_deps: SmallVec<[SlotId; 4]>,
    pub(super) succeeded: bool,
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

pub(super) struct MemoRunGuard {
    pub(super) mid: SlotId,
    pub(super) compute: Option<MemoComputeFn>,
    pub(super) old_deps: SmallVec<[SlotId; 4]>,
    pub(super) succeeded: bool,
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
                                    sig.subscribers.retain(|s| *s != Subscriber::Memo(self.mid));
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
