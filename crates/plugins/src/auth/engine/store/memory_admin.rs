use super::{MemoryEntityStore, StoredEdge, StoredEntity, now_utc_us};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use std::collections::{HashMap, HashSet, VecDeque};

impl MemoryEntityStore {
    pub(super) fn record_audit(
        &self,
        kind: AuthzChangeKind,
        actor: &Actor,
        uid: EntityUid,
        reason: &str,
        before: Option<serde_json::Value>,
        after: Option<serde_json::Value>,
    ) {
        if let Ok(mut event) = AuthzChangeEvent::new(kind, actor, uid, reason) {
            if let Some(val) = before {
                event = event.with_before(val);
            }
            if let Some(val) = after {
                event = event.with_after(val);
            }
            self.audit.record_change(event);
        }
    }

    pub(super) fn upsert_entity_sync(
        &self,
        entity: StoredEntity,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let (before, change_kind) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            guard.deleted_entities.remove(&entity.uid);
            let prev = guard
                .entities
                .insert(entity.uid.clone(), (entity.clone(), rev))
                .map(|(e, _)| e);
            if prev.is_none() {
                guard
                    .entity_created_at
                    .insert(entity.uid.clone(), now_utc_us());
            }
            let kind = if prev.is_some() {
                AuthzChangeKind::EntityUpdated
            } else {
                AuthzChangeKind::EntityCreated
            };
            (prev, kind)
        };
        self.record_audit(
            change_kind,
            actor,
            entity.uid.clone(),
            reason,
            before.and_then(|prev| serde_json::to_value(prev).ok()),
            serde_json::to_value(&entity).ok(),
        );
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    pub(super) fn delete_entity_sync(
        &self,
        uid: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let prev = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            guard.remove_edges_for_entity(uid, Some(rev));
            let prev = guard.entities.remove(uid).map(|(e, _)| e);
            if prev.is_some() {
                guard.entity_created_at.remove(uid);
                guard.deleted_entities.insert(uid.clone(), rev);
            }
            prev
        };
        self.record_audit(
            AuthzChangeKind::EntityDeleted,
            actor,
            uid.clone(),
            reason,
            prev.and_then(|p| serde_json::to_value(p).ok()),
            None,
        );
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    pub(super) fn load_closure_sync(&self, roots: &[EntityUid], now_us: i64) -> Vec<StoredEntity> {
        let guard = self.state.read();
        let mut visited: HashSet<EntityUid> = HashSet::new();
        let mut queue: VecDeque<EntityUid> = roots.iter().cloned().collect();
        let mut result = Vec::new();

        while let Some(uid) = queue.pop_front() {
            if !visited.insert(uid.clone()) {
                continue;
            }
            let mut entity = guard
                .entities
                .get(&uid)
                .map(|(e, _)| e.clone())
                .unwrap_or_else(|| StoredEntity::new(uid.clone()));

            if let Some(parents) = guard.edges_by_child.get(&uid) {
                for (parent, expires_at_us) in parents {
                    if expires_at_us.is_none_or(|exp| exp > now_us) {
                        entity.parents.insert(parent.clone());
                    }
                }
            }
            for parent in &entity.parents {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
            result.push(entity);
        }
        result
    }

    pub(super) fn list_edges_by_children_sync(
        &self,
        children: &[EntityUid],
        now_us: i64,
    ) -> HashMap<EntityUid, Vec<StoredEdge>> {
        if children.is_empty() {
            return HashMap::new();
        }
        let guard = self.state.read();
        let mut out: HashMap<EntityUid, Vec<StoredEdge>> = HashMap::with_capacity(children.len());
        let mut seen: HashSet<&EntityUid> = HashSet::with_capacity(children.len());
        for child in children {
            if !seen.insert(child) {
                continue;
            }
            let mut edges = match guard.edges_by_child.get(child) {
                Some(parents) => parents
                    .iter()
                    .filter(|(_, exp)| exp.is_none_or(|e| e > now_us))
                    .filter_map(|(parent, _)| {
                        guard
                            .edges
                            .get(&(child.clone(), parent.clone()))
                            .map(|(edge, _)| edge.clone())
                    })
                    .collect(),
                None => Vec::new(),
            };
            edges.sort_by(|a, b| a.parent.cmp(&b.parent));
            out.insert(child.clone(), edges);
        }
        out
    }

    pub(super) fn list_entity_created_at_by_type_sync(
        &self,
        entity_type: &str,
    ) -> HashMap<String, i64> {
        let guard = self.state.read();
        guard
            .entities
            .keys()
            .filter(|uid| uid.entity_type() == entity_type)
            .map(|uid| {
                let ts = guard.entity_created_at.get(uid).copied().unwrap_or(0);
                (uid.id().to_owned(), ts)
            })
            .collect()
    }

    pub(super) fn paginate_entity_ids_by_created_at_sync(
        &self,
        entity_type: &str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> (Vec<String>, u64) {
        let guard = self.state.read();
        let mut keyed: Vec<(i64, String)> = guard
            .entities
            .keys()
            .filter(|uid| uid.entity_type() == entity_type)
            .map(|uid| {
                let ts = guard.entity_created_at.get(uid).copied().unwrap_or(0);
                (ts, uid.id().to_owned())
            })
            .collect();
        let total = keyed.len() as u64;
        if total == 0 || limit == 0 {
            return (Vec::new(), total);
        }
        if descending {
            keyed.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        } else {
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        }
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        let page = keyed
            .into_iter()
            .skip(start)
            .take(take)
            .map(|(_, id)| id)
            .collect();
        (page, total)
    }

    pub(super) fn create_entity_unique_sync(
        &self,
        entity: StoredEntity,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let now = now_utc_us();
        {
            let mut guard = self.state.write();
            let exists = guard
                .entities
                .keys()
                .chain(guard.deleted_entities.keys())
                .any(|uid| {
                    uid.entity_type() == entity.uid.entity_type()
                        && uid.id().eq_ignore_ascii_case(entity.uid.id())
                });
            if exists {
                return Err(AuthzError::EntityAlreadyExists(format!(
                    "entity `{}` already exists",
                    entity.uid
                )));
            }
            guard.revision += 1;
            let rev = guard.revision;
            guard.entity_created_at.insert(entity.uid.clone(), now);
            guard
                .entities
                .insert(entity.uid.clone(), (entity.clone(), rev));
        }
        self.record_audit(
            AuthzChangeKind::EntityCreated,
            actor,
            entity.uid.clone(),
            reason,
            None,
            serde_json::to_value(&entity).ok(),
        );
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    pub(super) fn upsert_entities_atomic_sync(
        &self,
        entities: Vec<StoredEntity>,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        if entities.is_empty() {
            return Ok(());
        }
        let now = now_utc_us();
        let mut records = Vec::with_capacity(entities.len());
        {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            for entity in entities {
                guard.deleted_entities.remove(&entity.uid);
                let prev = guard
                    .entities
                    .insert(entity.uid.clone(), (entity.clone(), rev))
                    .map(|(e, _)| e);
                if prev.is_none() {
                    guard.entity_created_at.insert(entity.uid.clone(), now);
                }
                records.push((prev, entity));
            }
        }
        for (before, entity) in records {
            let kind = if before.is_some() {
                AuthzChangeKind::EntityUpdated
            } else {
                AuthzChangeKind::EntityCreated
            };
            self.record_audit(
                kind,
                actor,
                entity.uid.clone(),
                reason,
                before.and_then(|prev| serde_json::to_value(prev).ok()),
                serde_json::to_value(&entity).ok(),
            );
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }
}
