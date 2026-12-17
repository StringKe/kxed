use super::{EntityStore, StoredEdge, StoredEntity, StoredTemplateLink};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::collections::HashMap;

pub(super) fn default_list_edges_by_children<'a, S: EntityStore + ?Sized>(
    store: &'a S,
    children: &'a [EntityUid],
    now_us: i64,
) -> BoxFuture<'a, Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError>> {
    Box::pin(async move {
        let mut out = HashMap::with_capacity(children.len());
        for child in children {
            if out.contains_key(child) {
                continue;
            }
            let edges = store.list_edges_by_child(child, now_us).await?;
            out.insert(child.clone(), edges);
        }
        Ok(out)
    })
}

pub(super) fn default_paginate_entity_ids<'a, S: EntityStore + ?Sized>(
    store: &'a S,
    entity_type: &'a str,
    descending: bool,
    limit: u64,
    offset: u64,
) -> BoxFuture<'a, Result<(Vec<String>, u64), AuthzError>> {
    Box::pin(async move {
        let entities = store.list_entities_by_type(entity_type).await?;
        let total = entities.len() as u64;
        if total == 0 || limit == 0 {
            return Ok((Vec::new(), total));
        }
        let created_map = store.list_entity_created_at_by_type(entity_type).await?;
        let mut keyed: Vec<(i64, String)> = entities
            .into_iter()
            .map(|entity| {
                let id = entity.uid.id().to_owned();
                let created_at = created_map.get(&id).copied().unwrap_or(0);
                (created_at, id)
            })
            .collect();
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
        Ok((page, total))
    })
}

pub(super) fn default_create_entity_unique<'a, S: EntityStore + ?Sized>(
    store: &'a S,
    entity: StoredEntity,
    actor: &'a Actor,
    reason: &'a str,
) -> BoxFuture<'a, Result<(), AuthzError>> {
    Box::pin(async move {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let existing = store
            .list_entities_by_type(entity.uid.entity_type())
            .await?;
        if existing
            .iter()
            .any(|item| item.uid.id().eq_ignore_ascii_case(entity.uid.id()))
        {
            return Err(AuthzError::EntityAlreadyExists(format!(
                "entity `{}` already exists",
                entity.uid
            )));
        }
        store.upsert_entity(entity, actor, reason).await
    })
}

pub(super) fn default_upsert_entities_atomic<'a, S: EntityStore + ?Sized>(
    store: &'a S,
    entities: Vec<StoredEntity>,
    actor: &'a Actor,
    reason: &'a str,
) -> BoxFuture<'a, Result<(), AuthzError>> {
    Box::pin(async move {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        for entity in entities {
            store.upsert_entity(entity, actor, reason).await?;
        }
        Ok(())
    })
}

/// 校验策略模板链接写操作：非空理由、至少绑定一个槽位，且禁止主体自授链接。
pub(crate) fn validate_template_link_mutation(
    link: &StoredTemplateLink,
    actor: &Actor,
    reason: &str,
) -> Result<(), AuthzError> {
    if reason.trim().is_empty() {
        return Err(AuthzError::Internal(
            "authorization change requires a non-empty reason".to_owned(),
        ));
    }
    if link.link_id.trim().is_empty() || link.template_id.trim().is_empty() {
        return Err(AuthzError::InvalidEntityUid(
            "template link requires non-empty link_id and template_id".to_owned(),
        ));
    }
    if link.principal.is_none() && link.resource.is_none() {
        return Err(AuthzError::InvalidEntityUid(
            "template link must bind at least one of principal or resource".to_owned(),
        ));
    }
    if let Some(principal) = &link.principal {
        super::validate_edge_mutation(principal, actor, reason)?;
    }
    Ok(())
}
