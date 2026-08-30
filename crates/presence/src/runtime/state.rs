use super::*;

impl PresenceRuntime {
    pub(crate) fn next_sequence(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn request_recovery(&self) {
        self.recovery_revision.fetch_add(1, Ordering::Release);
    }

    fn live_generation(&self, node: NodeId) -> Option<u64> {
        self.fabric.live_node_generation(node)
    }

    fn accept_event<F>(
        &self,
        node: NodeId,
        generation: u64,
        revision: u64,
        apply: F,
    ) -> Result<bool, Reject>
    where
        F: FnOnce() -> Result<(), Reject>,
    {
        if self.live_generation(node) != Some(generation) {
            return Ok(false);
        }
        let mut versions = self.owner_versions.lock();
        let version = versions.entry(node).or_insert(OwnerVersion {
            generation,
            revision: 0,
        });
        if version.generation != generation {
            *version = OwnerVersion {
                generation,
                revision: 0,
            };
        }
        if revision <= version.revision {
            return Ok(false);
        }
        apply()?;
        version.revision = revision;
        Ok(true)
    }

    pub(crate) fn apply_put_value(&self, put: Put) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        let node = NodeId(put.node);
        self.accept_event(node, put.generation, put.seq, || {
            self.fabric.presence().put(put.uid, node, put.seq)
        })?;
        Ok(())
    }

    pub(crate) fn apply_evict_value(&self, evict: Evict) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        let node = NodeId(evict.node);
        self.accept_event(node, evict.generation, evict.seq, || {
            self.fabric.presence().evict(&evict.uid, node, evict.seq);
            Ok(())
        })?;
        Ok(())
    }

    pub(crate) fn apply_sync_frame(&self, frame: SyncFrame) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        match frame {
            SyncFrame::Begin {
                node,
                generation,
                revision,
                count,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                let mut versions = self.owner_versions.lock();
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if revision < version.revision {
                    return Ok(());
                }
                drop(versions);
                let mut pending = self.pending_syncs.lock();
                if pending
                    .get(&node)
                    .is_none_or(|current| revision >= current.revision)
                {
                    pending.insert(
                        node,
                        PendingSync {
                            generation,
                            revision,
                            expected: count,
                            seen: 0,
                        },
                    );
                }
            }
            SyncFrame::Entry {
                node,
                generation,
                revision,
                uid,
                seq,
            } => {
                let node = NodeId(node);
                if self
                    .owner_versions
                    .lock()
                    .get(&node)
                    .is_some_and(|version| {
                        version.generation == generation && version.revision > revision
                    })
                {
                    self.pending_syncs.lock().remove(&node);
                    return Ok(());
                }
                let mut pending = self.pending_syncs.lock();
                let Some(state) = pending.get_mut(&node) else {
                    return Ok(());
                };
                if state.generation != generation
                    || state.revision != revision
                    || state.seen >= state.expected
                {
                    pending.remove(&node);
                    self.request_recovery();
                    return Err(Reject::Busy);
                }
                if let Err(reject) = self
                    .fabric
                    .presence()
                    .sync_owner_entry(uid, node, seq, revision)
                {
                    pending.remove(&node);
                    self.request_recovery();
                    return Err(reject);
                }
                state.seen += 1;
            }
            SyncFrame::End {
                node,
                generation,
                revision,
                count,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                if self
                    .owner_versions
                    .lock()
                    .get(&node)
                    .is_some_and(|version| {
                        version.generation == generation && version.revision >= revision
                    })
                {
                    self.pending_syncs.lock().remove(&node);
                    return Ok(());
                }
                let complete = self
                    .pending_syncs
                    .lock()
                    .remove(&node)
                    .is_some_and(|state| {
                        state.generation == generation
                            && state.revision == revision
                            && state.expected == count
                            && state.seen == count
                    });
                if !complete {
                    self.request_recovery();
                    return Err(Reject::Busy);
                }
                let mut versions = self.owner_versions.lock();
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if version.revision > revision {
                    return Ok(());
                }
                version.revision = revision;
                drop(versions);
                self.fabric.presence().finish_owner_sync(node, revision);
            }
            SyncFrame::Empty {
                node,
                generation,
                revision,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                self.pending_syncs.lock().remove(&node);
                let mut versions = self.owner_versions.lock();
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if version.revision > revision {
                    return Ok(());
                }
                version.revision = revision;
                drop(versions);
                self.fabric.presence().finish_owner_sync(node, revision);
            }
        }
        Ok(())
    }
}
