use super::runtime::ScopedRuntime;
use super::scope::{
    check_runtime_id, try_with_rt_mut, with_rt_mut, EffectRunGuard, MemoRunGuard,
    RestoreSignalGuard,
};
use super::types::{Dep, Memo, RuntimeError, Signal, SlotId, Subscriber};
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
            record_dep(rt, Dep::Signal(self.id));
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
            let slot = rt.memos.get(self.id).ok_or(RuntimeError::Disposed)?;
            let dirty = slot.dirty || slot.value.is_none();
            record_dep(rt, Dep::Memo(self.id));
            Ok(dirty)
        })??;
        if need_recompute {
            recompute_memo(self.id);
        }
        try_with_rt_mut(|rt| {
            check_runtime_id(self.runtime_id, rt)?;
            record_dep(rt, Dep::Memo(self.id));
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

pub(super) fn add_subscriber(rt: &mut ScopedRuntime, dep: Dep, sub: Subscriber) {
    match dep {
        Dep::Signal(sig_id) => {
            if let Some(sig) = rt.signals.get_mut(sig_id) {
                if !sig.subscribers.contains(&sub) {
                    sig.subscribers.push(sub);
                }
            }
        }
        Dep::Memo(memo_id) => {
            if let Some(m) = rt.memos.get_mut(memo_id) {
                if !m.subscribers.contains(&sub) {
                    m.subscribers.push(sub);
                }
            }
        }
    }
}

pub(super) fn remove_subscriber(rt: &mut ScopedRuntime, dep: Dep, sub: Subscriber) {
    match dep {
        Dep::Signal(sig_id) => {
            if let Some(sig) = rt.signals.get_mut(sig_id) {
                sig.subscribers.retain(|s| *s != sub);
            }
        }
        Dep::Memo(memo_id) => {
            if let Some(m) = rt.memos.get_mut(memo_id) {
                m.subscribers.retain(|s| *s != sub);
            }
        }
    }
}

fn record_dep(rt: &mut ScopedRuntime, dep: Dep) {
    let Some(&active) = rt.active_stack.last() else {
        return;
    };
    add_subscriber(rt, dep, active);
    match active {
        Subscriber::Effect(eid) => {
            if let Some(eff) = rt.effects.get_mut(eid) {
                if !eff.deps.contains(&dep) {
                    eff.deps.push(dep);
                }
            }
        }
        Subscriber::Memo(mid) => {
            if let Some(m) = rt.memos.get_mut(mid) {
                if !m.deps.contains(&dep) {
                    m.deps.push(dep);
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
    let Some((old_deps, compute)) = with_rt_mut(|rt| {
        let m = rt.memos.get_mut(mid)?;
        let cb = m.compute.take()?;
        let old_deps = std::mem::take(&mut m.deps);
        rt.active_stack.push(Subscriber::Memo(mid));
        Some((old_deps, cb))
    }) else {
        return;
    };

    let mut guard = MemoRunGuard {
        mid,
        compute: Some(compute),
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
    let Some((old_deps, cb)) = with_rt_mut(|rt| {
        let eff = rt.effects.get_mut(eid)?;
        let cb = eff.callback.take()?;
        let old_deps = std::mem::take(&mut eff.deps);
        rt.active_stack.push(Subscriber::Effect(eid));
        Some((old_deps, cb))
    }) else {
        return;
    };

    let mut guard = EffectRunGuard {
        eid,
        cb: Some(cb),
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
