use super::binding::{MountBatch, MountOp};
use super::handles::{flush_dirty_effects, recompute_memo, run_effect};
use super::runtime::ScopedRuntime;
use super::scope::{check_runtime_id, try_with_rt_mut, with_rt_mut, ACTIVE_RT};
use super::types::{
    EffectId, EffectSlot, Memo, MemoComputeFn, MemoSlot, OwnerId, OwnerSlot, RuntimeError, Signal,
    SignalSlot, SlotId, Subscriber,
};
use smallvec::SmallVec;
use std::any::Any;
use std::marker::PhantomData;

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
