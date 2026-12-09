//! Cedar 统一授权引擎实现（`kxed_core::auth::Authorizer`）。

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::builtin_policies::{
    builtin_guardrail_policies, BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID,
    BUILTIN_FORBID_RESTRICTED_TOKEN_ID,
};
use crate::auth::engine::filter::compile_filter_plan;
use crate::auth::engine::schema::build_cedar_schema;
use crate::auth::engine::store::{
    build_cedar_context, build_cedar_entities, now_utc_us, parse_action_uid, to_cedar_uid,
    EntityStore, MemoryEntityStore, StoredEntity,
};
use cedar_policy::{
    Authorizer as CedarCoreAuthorizer, Decision, PolicyId, PolicySet, Request as CedarRequest,
    Schema, ValidationMode, Validator,
};
use kxed_core::audit::AuthzDecisionEvent;
use kxed_core::auth::{
    AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason,
    EntityUid, FilterPlan, FilterRequest, SchemaRegistry,
};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

struct CompiledPolicies {
    policy_set: PolicySet,
    policy_names: HashMap<PolicyId, String>,
    revision: u64,
}

/// 基于 Cedar（`cedar-policy` 4.15）的唯一进程内授权引擎。
pub struct CedarAuthorizer {
    schema: Schema,
    compiled: RwLock<CompiledPolicies>,
    cedar: CedarCoreAuthorizer,
    store: Arc<dyn EntityStore>,
    audit: Arc<dyn AuthzAuditSink>,
    audit_decisions: bool,
}

impl CedarAuthorizer {
    /// 使用 [`SchemaRegistry`]、业务策略源码与 [`EntityStore`] 构建引擎。
    ///
    /// 启动期强制执行：
    /// 1. 自动注入框架内置全局 `forbid` 护栏策略；
    /// 2. 校验全部 `@id` 注解唯一；
    /// 3. 执行 `ValidationMode::Strict` 严格校验，任一错误即阻止启动。
    pub fn build(
        registry: &SchemaRegistry,
        policy_src: &str,
        store: Arc<dyn EntityStore>,
    ) -> Result<Self, AuthzError> {
        let schema = build_cedar_schema(registry)?;
        Self::from_schema(schema, policy_src, store, true)
    }

    /// 从已编译的 `cedar_policy::Schema` 与策略源码构建（支持测试与自定义 Schema）。
    pub fn from_schema(
        schema: Schema,
        policy_src: &str,
        store: Arc<dyn EntityStore>,
        include_builtin_guardrails: bool,
    ) -> Result<Self, AuthzError> {
        let compiled = compile_and_validate(&schema, policy_src, include_builtin_guardrails, 0)?;
        Ok(Self {
            schema,
            compiled: RwLock::new(compiled),
            cedar: CedarCoreAuthorizer::new(),
            store,
            audit: Arc::new(TracingAuthzAuditSink),
            audit_decisions: true,
        })
    }

    /// 从目录加载所有 `*.cedar` 文件（按文件名排序拼接）。
    pub fn load_policies_dir(dir: &Path) -> Result<String, AuthzError> {
        if !dir.exists() {
            return Ok(String::new());
        }
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .map_err(|err| {
                AuthzError::Schema(format!(
                    "failed to read policies directory `{}`: {err}",
                    dir.display()
                ))
            })?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("cedar"))
            .collect();
        files.sort();

        let mut combined = String::new();
        for file in files {
            let content = std::fs::read_to_string(&file).map_err(|err| {
                AuthzError::Schema(format!(
                    "failed to read policy file `{}`: {err}",
                    file.display()
                ))
            })?;
            combined.push_str(&content);
            combined.push('\n');
        }
        Ok(combined)
    }

    /// 创建默认内存存储的轻量实例（适合单机快速起步或空策略默认拒绝启动）。
    pub fn in_memory(registry: &SchemaRegistry, policy_src: &str) -> Result<Self, AuthzError> {
        Self::build(registry, policy_src, Arc::new(MemoryEntityStore::new()))
    }

    /// 替换审计接收器（默认 [`TracingAuthzAuditSink`]）。
    #[must_use]
    pub fn with_audit_sink(mut self, sink: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = sink;
        self
    }

    /// 控制是否全量记录授权决策审计（默认 `true`）。
    #[must_use]
    pub fn with_audit_decisions(mut self, enabled: bool) -> Self {
        self.audit_decisions = enabled;
        self
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn store(&self) -> &Arc<dyn EntityStore> {
        &self.store
    }

    pub fn revision(&self) -> u64 {
        self.compiled.read().revision
    }

    /// 原子热替换策略集（经 Strict 校验通过后才切换，失败保持旧策略不变）。
    pub fn reload_policies(&self, policy_src: &str, revision: u64) -> Result<(), AuthzError> {
        let next = compile_and_validate(&self.schema, policy_src, true, revision)?;
        *self.compiled.write() = next;
        Ok(())
    }

    /// 在仅同步实体/边（策略未变）时推进本地引擎版本号。
    pub fn advance_revision(&self, revision: u64) {
        let mut guard = self.compiled.write();
        if revision > guard.revision {
            guard.revision = revision;
        }
    }

    fn record_decision(&self, request: &AuthzRequest, decision: &AuthzDecision) {
        if self.audit_decisions {
            let event = AuthzDecisionEvent::from_request_and_decision(request, decision);
            self.audit.record_decision(event);
        }
    }
}

fn compile_and_validate(
    schema: &Schema,
    policy_src: &str,
    include_builtin_guardrails: bool,
    revision: u64,
) -> Result<CompiledPolicies, AuthzError> {
    let full_src = if include_builtin_guardrails {
        format!("{}\n{}", builtin_guardrail_policies(), policy_src)
    } else {
        policy_src.to_owned()
    };

    let policy_set = PolicySet::from_str(&full_src)
        .map_err(|err| AuthzError::Schema(format!("Cedar policy parse error: {err}")))?;

    // 校验 @id 注解唯一性并构建 PolicyId -> 可读名映射。
    let mut policy_names = HashMap::new();
    let mut seen_ids = HashSet::new();
    for policy in policy_set.policies() {
        let display = match policy.annotation("id") {
            Some(id) => {
                if !seen_ids.insert(id.to_owned()) {
                    return Err(AuthzError::Schema(format!(
                        "duplicate Cedar policy @id({id:?})"
                    )));
                }
                id.to_owned()
            }
            None => policy.id().to_string(),
        };
        policy_names.insert(policy.id().clone(), display);
    }

    let validator = Validator::new(schema.clone());
    let validation = validator.validate(&policy_set, ValidationMode::Strict);
    if !validation.validation_passed() {
        let errors: Vec<String> = validation
            .validation_errors()
            .map(|err| err.to_string())
            .collect();
        return Err(AuthzError::Schema(format!(
            "Cedar policy strict validation failed ({} error(s)): {}",
            errors.len(),
            errors.join("; ")
        )));
    }

    Ok(CompiledPolicies {
        policy_set,
        policy_names,
        revision,
    })
}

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

            let mut stored = self.store.load_closure(&roots, now_utc_us()).await?;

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

            let entities = build_cedar_entities(&stored, Some(&self.schema))?;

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
            let stored = self.store.load_closure(&roots, now_utc_us()).await?;
            let compiled = self.compiled.read();
            compile_filter_plan(
                &self.schema,
                &compiled.policy_set,
                &compiled.policy_names,
                request,
                &stored,
            )
        })
    }
}
