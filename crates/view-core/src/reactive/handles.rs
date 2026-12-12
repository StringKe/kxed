use super::runtime::ScopedRuntime;
use super::scope::{
    check_runtime_id, try_with_rt_mut, with_rt_mut, EffectRunGuard, MemoRunGuard,
    RestoreSignalGuard,
};
use super::types::{Memo, RuntimeError, Signal, SlotId, Subscriber};
use smallvec::SmallVec;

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

pub(super) fn mark_subscribers_dirty(subs: SmallVec<[Subscriber; 2]>) {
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

pub(super) fn recompute_memo(mid: SlotId) {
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

pub(super) fn run_effect(eid: SlotId) {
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

pub(super) fn flush_dirty_effects() {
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
