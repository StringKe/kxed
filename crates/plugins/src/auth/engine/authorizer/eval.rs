use super::CedarAuthorizer;
use crate::auth::engine::builtin_policies::{
    BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID, BUILTIN_FORBID_RESTRICTED_TOKEN_ID,
};
use crate::auth::engine::filter::compile_filter_plan;
use crate::auth::engine::store::{
    build_cedar_context, build_cedar_entities, now_utc_us, parse_action_uid, to_cedar_uid,
    StoredEntity,
};
use cedar_policy::{Decision, Request as CedarRequest};
use kxed_core::auth::{
    AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason,
    EntityUid, FilterPlan, FilterRequest,
};
use std::time::Instant;

impl Authorizer for CedarAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let started = Instant::now();
            let principal_uid = to_cedar_uid(&request.principal)?;
            let action_uid = parse_action_uid(&request.action)?;

            let effective_resource = match &request.resource {
                Some(uid) => uid.clone(),
                None => {
                    let rt = request.resource_type.as_deref().unwrap_or("Resource");
                    EntityUid::new(rt, "__collection__")?
                }
            };
            let resource_uid = to_cedar_uid(&effective_resource)?;

            let context = build_cedar_context(
                &request.context,
                &request.action,
                Some((&self.schema, &action_uid)),
            )?;
            let cedar_req = CedarRequest::new(
                principal_uid,
                action_uid,
                resource_uid,
                context,
                Some(&self.schema),
            )
            .map_err(|err| {
                AuthzError::Schema(format!("Cedar request failed schema validation: {err}"))
            })?;

            // 收集根实体并从 EntityStore 加载闭包（含 context.on_behalf_of 发起人实体与角色/组闭包）。
            let mut roots = vec![request.principal.clone(), effective_resource.clone()];
            if let Some(on_behalf_of) = &request.context.on_behalf_of {
                roots.push(on_behalf_of.clone());
            }
            for val in request.resource_attrs.values() {
                if let AttrValue::Entity(uid) = val {
                    roots.push(uid.clone());
                }
            }
            for val in request.context.metadata.values() {
                if let AttrValue::Entity(uid) = val {
                    roots.push(uid.clone());
                }
            }

            let _snapshot_guard = self.snapshot_gate.read().await;
            let mut stored =
                crate::auth::engine::closure_cache::load_closure(&self.store, &roots, now_utc_us())
                    .await?;

            // 将请求附带的资源属性叠加到目标资源实体上（调用方最新内存快照优先）。
            if !request.resource_attrs.is_empty() {
                if let Some(target) = stored.iter_mut().find(|e| e.uid == effective_resource) {
                    for (k, v) in &request.resource_attrs {
                        target.attrs.insert(k.clone(), v.clone());
                    }
                } else {
                    let mut res_entity = StoredEntity::new(effective_resource);
                    res_entity.attrs = request.resource_attrs.clone();
                    stored.push(res_entity);
                }
            }

            let entities =
                build_cedar_entities(&stored, Some(&self.schema), self.entity_projection.as_ref())?;

            let (decision_raw, matched_policies, errors) = {
                let compiled = self.compiled.read();
                let resp = self
                    .cedar
                    .is_authorized(&cedar_req, &compiled.policy_set, &entities);
                let matched: Vec<String> = resp
                    .diagnostics()
                    .reason()
                    .map(|pid| {
                        compiled
                            .policy_names
                            .get(pid)
                            .cloned()
                            .unwrap_or_else(|| pid.to_string())
                    })
                    .collect();
                let errs: Vec<String> = resp
                    .diagnostics()
                    .errors()
                    .map(|err| err.to_string())
                    .collect();
                (resp.decision(), matched, errs)
            };

            let duration_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;

            // 强制 fail-closed：任何求值错误一律判拒。
            let decision = if !errors.is_empty() {
                let mut d = AuthzDecision::eval_error(errors, duration_us);
                d.matched_policies = matched_policies;
                d
            } else {
                match decision_raw {
                    Decision::Allow => AuthzDecision::allow(matched_policies, duration_us),
                    Decision::Deny => {
                        let deny_reason = if matched_policies
                            .iter()
                            .any(|id| id == BUILTIN_FORBID_RESTRICTED_TOKEN_ID)
                        {
                            DenyReason::RestrictedTokenOutOfScope
                        } else if matched_policies
                            .iter()
                            .any(|id| id == BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID)
                        {
                            DenyReason::ImpersonatorRestricted
                        } else if matched_policies.is_empty() {
                            DenyReason::NoMatchingPermit
                        } else {
                            DenyReason::ExplicitForbid {
                                policy_ids: matched_policies.clone(),
                            }
                        };
                        AuthzDecision::deny(matched_policies, deny_reason, duration_us)
                    }
                }
            };

            self.record_decision(request, &decision);
            Ok(decision)
        })
    }

    fn plan_filter<'a>(
        &'a self,
        request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move {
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
            let stored =
                crate::auth::engine::closure_cache::load_closure(&self.store, &roots, now_utc_us())
                    .await?;
            let compiled = self.compiled.read();
            compile_filter_plan(
                &self.schema,
                self.entity_projection.as_ref(),
                &compiled.policy_set,
                &compiled.policy_names,
                request,
                &stored,
            )
        })
    }
}
