use super::CedarAuthorizer;
use crate::auth::engine::filter::compile_filter_plan;
use crate::auth::engine::store::{
    StoredEntity, build_cedar_context, build_cedar_entities, now_utc_us, parse_action_uid,
    to_cedar_uid,
};
use cedar_policy::{Decision, EntityTypeName, Request as CedarRequest};
use kxed_core::auth::{
    AttrValue, AuthzError, BatchAuthzRequest, BatchResource, ColumnMapping, EntityUid,
    FilterRequest,
};
use std::collections::HashMap;
use std::str::FromStr;

impl CedarAuthorizer {
    /// 批量判定内存资源目录：单次持快照读锁并仅加载一次主体闭包，无资源父级层级时优先走 TPE 内存求值（$O(N)$），
    /// 遇资源侧层级闭包等 TPE 不可翻译残差再回退共享实体集的批量 Cedar 求值。
    pub(super) async fn authorize_batch_impl(
        &self,
        request: &BatchAuthzRequest,
    ) -> Result<Vec<bool>, AuthzError> {
        if request.resources.is_empty() {
            return Ok(Vec::new());
        }
        for item in &request.resources {
            if item.uid.entity_type() != request.resource_type {
                return Err(AuthzError::InvalidEntityUid(format!(
                    "batch resource `{}` does not match expected resource_type `{}`",
                    item.uid, request.resource_type
                )));
            }
        }

        let mut roots = vec![request.principal.clone()];
        if let Some(on_behalf_of) = &request.context.on_behalf_of {
            roots.push(on_behalf_of.clone());
        }
        for val in request.context.metadata.values() {
            if let AttrValue::Entity(uid) = val {
                roots.push(uid.clone());
            }
        }

        let _snapshot_guard = self.snapshot_gate.read().await;
        let now_us = now_utc_us();
        let stored_base =
            crate::auth::engine::closure_cache::load_closure(&self.store, &roots, now_us).await?;
        let eval_ctx = self
            .ability_map
            .read()
            .expand_context(&request.context, &request.action);

        if self.can_try_memory_tpe(&request.resource_type, &request.resources) {
            let effective_mappings = self.effective_batch_mappings(request);
            let filter_req = FilterRequest {
                principal: request.principal.clone(),
                action: request.action.clone(),
                resource_type: request.resource_type.clone(),
                column_mappings: effective_mappings.clone(),
                context: eval_ctx.clone(),
            };
            let tpe_result = {
                let compiled = self.compiled.read();
                compile_filter_plan(
                    &self.schema,
                    self.entity_projection.as_ref(),
                    &compiled.policy_set,
                    &compiled.policy_names,
                    &filter_req,
                    &stored_base,
                )
            };
            match tpe_result {
                Ok(plan) => {
                    return Ok(plan.eval_batch(&request.resources, &effective_mappings));
                }
                Err(AuthzError::FilterTranslation(_)) => {}
                Err(err) => return Err(err),
            }
        }

        self.eval_batch_shared_cedar(request, &eval_ctx, stored_base, now_us)
            .await
    }

    fn can_try_memory_tpe(&self, resource_type: &str, resources: &[BatchResource]) -> bool {
        let Some(projection) = self.entity_projection.as_ref() else {
            return false;
        };
        let Ok(type_name) = EntityTypeName::from_str(resource_type) else {
            return false;
        };
        let Some(spec) = projection.get(&type_name) else {
            return false;
        };
        if !spec.allowed_parents.is_empty() {
            return false;
        }
        // 所有必填属性均已随内存资源提供时无需访问 EntityStore，可直接走 TPE + 预编译内存求值。
        let has_missing_required = spec.attr_types.iter().any(|(name, (_, nullable))| {
            !*nullable && resources.iter().any(|r| !r.attrs.contains_key(name))
        });
        !has_missing_required
    }

    fn effective_batch_mappings(&self, request: &BatchAuthzRequest) -> Vec<ColumnMapping> {
        match self.entity_projection.as_ref() {
            Some(projection) => {
                projection.merge_column_mappings(&request.resource_type, &request.column_mappings)
            }
            None => request.column_mappings.clone(),
        }
    }

    async fn eval_batch_shared_cedar(
        &self,
        request: &BatchAuthzRequest,
        eval_ctx: &kxed_core::auth::AuthContext,
        mut stored: Vec<StoredEntity>,
        now_us: i64,
    ) -> Result<Vec<bool>, AuthzError> {
        let principal_uid = to_cedar_uid(&request.principal)?;
        let action_uid = parse_action_uid(&request.action)?;
        let context =
            build_cedar_context(eval_ctx, &request.action, Some((&self.schema, &action_uid)))?;

        let mut extra_roots: Vec<EntityUid> = Vec::new();
        for item in &request.resources {
            if self.needs_store_lookup(&item.uid, true, false, &item.attrs) {
                extra_roots.push(item.uid.clone());
            }
            for val in item.attrs.values() {
                if let AttrValue::Entity(uid) = val {
                    if self.needs_store_lookup(uid, false, false, &item.attrs) {
                        extra_roots.push(uid.clone());
                    }
                }
            }
        }
        if !extra_roots.is_empty() {
            let extra =
                crate::auth::engine::closure_cache::load_closure(&self.store, &extra_roots, now_us)
                    .await?;
            let mut by_uid: HashMap<EntityUid, usize> = stored
                .iter()
                .enumerate()
                .map(|(i, e)| (e.uid.clone(), i))
                .collect();
            for entity in extra {
                if !by_uid.contains_key(&entity.uid) {
                    by_uid.insert(entity.uid.clone(), stored.len());
                    stored.push(entity);
                }
            }
        }

        let mut by_uid: HashMap<EntityUid, usize> = stored
            .iter()
            .enumerate()
            .map(|(i, e)| (e.uid.clone(), i))
            .collect();
        if !by_uid.contains_key(&request.principal) {
            by_uid.insert(request.principal.clone(), stored.len());
            stored.push(StoredEntity::new(request.principal.clone()));
        }
        for item in &request.resources {
            if let Some(&idx) = by_uid.get(&item.uid) {
                for (k, v) in &item.attrs {
                    stored[idx].attrs.insert(k.clone(), v.clone());
                }
            } else {
                let mut entity = StoredEntity::new(item.uid.clone());
                entity.attrs = item.attrs.clone();
                by_uid.insert(item.uid.clone(), stored.len());
                stored.push(entity);
            }
        }

        let entities =
            build_cedar_entities(&stored, Some(&self.schema), self.entity_projection.as_ref())?;
        let compiled = self.compiled.read();
        let mut results = Vec::with_capacity(request.resources.len());
        for item in &request.resources {
            let resource_uid = to_cedar_uid(&item.uid)?;
            let cedar_req = CedarRequest::new(
                principal_uid.clone(),
                action_uid.clone(),
                resource_uid,
                context.clone(),
                Some(&self.schema),
            )
            .map_err(|err| {
                AuthzError::Schema(format!("Cedar request failed schema validation: {err}"))
            })?;
            let resp = self
                .cedar
                .is_authorized(&cedar_req, &compiled.policy_set, &entities);
            let allowed =
                resp.decision() == Decision::Allow && resp.diagnostics().errors().next().is_none();
            results.push(allowed);
        }
        Ok(results)
    }
}
