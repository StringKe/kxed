use kxed_fabric::{NodeId, Reject, TaskLoadSnapshot, MAX_NODES};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

pub(crate) struct DispatchLoad {
    active: AtomicU32,
    task_depth: AtomicU32,
    reserved: Mutex<[(NodeId, u32); MAX_NODES]>,
}

impl Default for DispatchLoad {
    fn default() -> Self {
        Self {
            active: AtomicU32::new(0),
            task_depth: AtomicU32::new(0),
            reserved: Mutex::new([(NodeId(0), 0); MAX_NODES]),
        }
    }
}

impl DispatchLoad {
    pub(crate) fn publish_task_depth(&self, depth: u32) -> u32 {
        self.task_depth.store(depth, Ordering::Relaxed);
        depth.saturating_add(self.active.load(Ordering::Relaxed))
    }

    pub(crate) fn enter(self: &Arc<Self>) -> DispatchActive {
        self.active.fetch_add(1, Ordering::Relaxed);
        DispatchActive(self.clone())
    }

    /// 空闲本机的排序键 `(0, false, local)` 已是最小值，`reserve` 必然选它，不必读取各 peer 负载。
    pub(crate) fn reserve_idle_local(self: &Arc<Self>) -> Option<DispatchReservation> {
        (self.task_depth.load(Ordering::Relaxed) == 0 && self.active.load(Ordering::Relaxed) == 0)
            .then(|| DispatchReservation::Local {
                _active: self.enter(),
            })
    }

    pub(crate) fn reserve(
        self: &Arc<Self>,
        local: NodeId,
        candidates: &TaskLoadSnapshot,
    ) -> Result<(NodeId, DispatchReservation), Reject> {
        let candidates = candidates.as_slice();
        if candidates.is_empty() {
            return Err(Reject::NoRoute);
        }
        if matches!(candidates, [(node, _)] if *node == local) {
            return Ok((
                local,
                DispatchReservation::Local {
                    _active: self.enter(),
                },
            ));
        }
        let mut reserved = self.reserved.lock();
        let target = candidates
            .iter()
            .min_by_key(|&&(node, depth)| {
                let depth = if node == local {
                    self.task_depth
                        .load(Ordering::Relaxed)
                        .saturating_add(self.active.load(Ordering::Relaxed))
                } else {
                    let held = reserved
                        .iter()
                        .find(|(id, _)| *id == node)
                        .map_or(0, |(_, count)| *count);
                    // gossip 可能已经包含本发送方的在途调用，取下界避免重复相加。
                    depth.max(held)
                };
                (depth, node != local, node)
            })
            .map(|(node, _)| *node)
            .expect("nonempty eligible snapshot");
        if target == local {
            return Ok((
                local,
                DispatchReservation::Local {
                    _active: self.enter(),
                },
            ));
        }
        let index = reserved
            .iter()
            .position(|(node, count)| *node == target && *count > 0)
            .or_else(|| reserved.iter().position(|(_, count)| *count == 0))
            .ok_or(Reject::Busy)?;
        let count = reserved[index].1.checked_add(1).ok_or(Reject::Busy)?;
        reserved[index] = (target, count);
        Ok((
            target,
            DispatchReservation::Remote {
                load: self.clone(),
                node: target,
            },
        ))
    }
}

pub(crate) struct DispatchActive(Arc<DispatchLoad>);

impl Drop for DispatchActive {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) enum DispatchReservation {
    Local {
        _active: DispatchActive,
    },
    Remote {
        load: Arc<DispatchLoad>,
        node: NodeId,
    },
}

impl Drop for DispatchReservation {
    fn drop(&mut self) {
        match self {
            Self::Local { .. } => {}
            Self::Remote { load, node } => {
                let mut reserved = load.reserved.lock();
                let (_, count) = reserved
                    .iter_mut()
                    .find(|(id, _)| id == node)
                    .expect("live dispatch reservation");
                *count -= 1;
            }
        }
    }
}
