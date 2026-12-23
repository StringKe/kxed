//! Cedar 统一授权引擎实现（`kxed_core::auth::Authorizer`）。

mod batch;
mod compile;
mod eval;

pub(crate) use self::compile::offload;
use self::compile::{compile_and_validate, compile_and_validate_with_templates};
use crate::auth::engine::ability_map::TokenAbilityMap;
use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::schema::{build_cedar_schema_json, EntitySchemaProjection};
use crate::auth::engine::store::{
    now_utc_us, EntityStore, MemoryEntityStore, StoredPolicyTemplate, StoredTemplateLink,
};
use cedar_policy::{Authorizer as CedarCoreAuthorizer, PolicyId, PolicySet, Schema};
use kxed_core::audit::AuthzDecisionEvent;
use kxed_core::auth::{
    AttrValue, AuthzDecision, AuthzError, AuthzRequest, EntityUid, SchemaRegistry,
};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub(crate) struct CompiledPolicies {
    pub(super) policy_set: PolicySet,
    pub(super) policy_names: HashMap<PolicyId, String>,
    pub(super) authority_id: Option<String>,
    pub(super) revision: u64,
}

/// 基于 Cedar（`cedar-policy` 4.15）的唯一进程内授权引擎。
pub struct CedarAuthorizer {
    pub(super) schema: Schema,
    pub(super) entity_projection: Option<EntitySchemaProjection>,
    pub(super) compiled: RwLock<CompiledPolicies>,
    pub(super) snapshot_gate: tokio::sync::RwLock<()>,
    pub(super) cedar: CedarCoreAuthorizer,
    pub(super) store: Arc<dyn EntityStore>,
    /// 构建时传入的本地策略（`policies_dir` 与内联策略）；Spoke 同步 Hub 策略时叠加在它之上，不被全量快照冲掉。
    base_policies: String,
    audit: Arc<dyn AuthzAuditSink>,
    audit_decisions: bool,
    schema_principals: Vec<String>,
    pub(super) ability_map: RwLock<TokenAbilityMap>,
}

impl CedarAuthorizer {
    /// 使用 [`SchemaRegistry`]、业务策略源码与 [`EntityStore`] 构建引擎。
    /// 启动期注入内置 `forbid` 护栏，校验 `@id` 唯一并执行 `ValidationMode::Strict`。
    pub fn build(
        registry: &SchemaRegistry,
        policy_src: &str,
        store: Arc<dyn EntityStore>,
    ) -> Result<Self, AuthzError> {
        let schema_json = build_cedar_schema_json(registry);
        let projection = EntitySchemaProjection::from_schema_json(&schema_json);
        let schema = Schema::from_json_value(schema_json)
            .map_err(|err| AuthzError::Schema(format!("failed to compile Cedar schema: {err}")))?;
        let mut authorizer = Self::from_schema(schema, policy_src, store, true)?;
        authorizer.entity_projection = Some(projection);
        authorizer.schema_principals = registry
            .entities()
            .filter(|e| e.table.is_none() && e.columns.is_empty())
            .map(|e| e.name.clone())
            .collect();
        Ok(authorizer)
    }

    /// 从已编译的 `cedar_policy::Schema` 与策略源码构建（支持测试与自定义 Schema）。
    pub fn from_schema(
        schema: Schema,
        policy_src: &str,
        store: Arc<dyn EntityStore>,
        include_builtin_guardrails: bool,
    ) -> Result<Self, AuthzError> {
        let compiled =
            compile_and_validate(&schema, policy_src, include_builtin_guardrails, None, 0)?;
        Ok(Self {
            schema,
            entity_projection: None,
            compiled: RwLock::new(compiled),
            snapshot_gate: tokio::sync::RwLock::new(()),
            cedar: CedarCoreAuthorizer::new(),
            store,
            base_policies: policy_src.to_owned(),
            audit: Arc::new(TracingAuthzAuditSink),
            audit_decisions: true,
            schema_principals: Vec::new(),
            ability_map: RwLock::new(TokenAbilityMap::new()),
        })
    }

    /// 从目录加载所有 `*.cedar` 文件（按文件名排序拼接）。
    pub fn load_policies_dir(dir: &Path) -> Result<String, AuthzError> {
        compile::load_policies_dir(dir)
    }

    /// 构造期配置受限令牌（PAT）粗粒度 ability 到 Cedar 动作 ID 的策略映射表。
    #[must_use]
    pub fn with_token_ability_map(self, map: TokenAbilityMap) -> Self {
        *self.ability_map.write() = map;
        self
    }

    /// 运行期替换受限令牌（PAT）粗粒度 ability 到 Cedar 动作 ID 的策略映射表。
    pub fn set_token_ability_map(&self, map: TokenAbilityMap) {
        *self.ability_map.write() = map;
    }

    /// 读取当前生效的受限令牌 ability 策略映射表快照。
    pub fn token_ability_map(&self) -> TokenAbilityMap {
        self.ability_map.read().clone()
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

    /// 当 Schema 未声明当前 `guard` 实体类型但声明了标准员工/人类主体类型时，自动推断主体实体类型。
    #[cfg(feature = "livecell-fly")]
    pub(crate) fn inferred_principal_type(&self, guard: &str) -> Option<&str> {
        if self.schema_principals.iter().any(|name| name == guard) {
            return None;
        }
        ["Employee", "AdminUser", "User"]
            .into_iter()
            .find(|&preferred| self.schema_principals.iter().any(|name| name == preferred))
    }

    pub fn store(&self) -> &Arc<dyn EntityStore> {
        &self.store
    }

    pub(crate) fn base_policies(&self) -> &str {
        &self.base_policies
    }

    pub fn revision(&self) -> u64 {
        self.compiled.read().revision
    }

    /// 返回当前生效策略快照所对应的 Hub 权威实例标识（未绑定或单机模式为 `None`）。
    pub fn authority_id(&self) -> Option<String> {
        self.compiled.read().authority_id.clone()
    }

    /// 原子热替换策略集（经 Strict 校验通过后才切换，失败保持旧策略不变）。编译在调用线程上同步进行，策略多时放进 `spawn_blocking`。
    pub fn reload_policies(&self, policy_src: &str, revision: u64) -> Result<(), AuthzError> {
        let authority_id = self.authority_id();
        let next = self.prepare_policies(policy_src, authority_id, revision)?;
        self.publish_prepared_policies(next);
        Ok(())
    }

    /// 原子热替换策略集（含 Cedar 策略模板与模板链接）。
    pub fn reload_policies_with_templates(
        &self,
        policy_src: &str,
        templates: &[StoredPolicyTemplate],
        links: &[StoredTemplateLink],
        revision: u64,
    ) -> Result<(), AuthzError> {
        let authority_id = self.authority_id();
        let next = compile_and_validate_with_templates(
            &self.schema,
            policy_src,
            templates,
            links,
            true,
            authority_id,
            revision,
        )?;
        self.publish_prepared_policies(next);
        Ok(())
    }

    /// 从绑定的 [`EntityStore`] 重新加载静态策略、Cedar 策略模板与有效链接，经 Strict 校验后原子切换。
    pub async fn reload_from_store(&self) -> Result<(), AuthzError> {
        let now_us = now_utc_us();
        let policies = self.store.list_policies().await?;
        let templates = self.store.list_policy_templates().await?;
        let links = self.store.list_template_links(now_us).await?;
        let revision = self.store.current_revision().await?;
        let mut combined = self.base_policies.clone();
        combined.push('\n');
        for policy in &policies {
            if policy.enabled {
                combined.push_str(&policy.source);
                combined.push('\n');
            }
        }
        let authority_id = self.authority_id();
        let prepared = self
            .prepare_policies_with_templates(combined, templates, links, authority_id, revision)
            .await?;
        self.publish_prepared_policies(prepared);
        Ok(())
    }

    /// 预编译并严格校验新策略集（不修改当前生效快照），供同步两阶段原子发布使用。
    pub(crate) fn prepare_policies(
        &self,
        policy_src: &str,
        authority_id: Option<String>,
        revision: u64,
    ) -> Result<CompiledPolicies, AuthzError> {
        compile_and_validate(&self.schema, policy_src, true, authority_id, revision)
    }

    /// 预编译并严格校验含 Cedar 策略模板与模板链接的策略集（不修改当前生效快照）。
    pub(crate) async fn prepare_policies_with_templates(
        &self,
        policy_src: String,
        templates: Vec<StoredPolicyTemplate>,
        links: Vec<StoredTemplateLink>,
        authority_id: Option<String>,
        revision: u64,
    ) -> Result<CompiledPolicies, AuthzError> {
        let schema = self.schema.clone();
        offload(move || {
            compile_and_validate_with_templates(
                &schema,
                &policy_src,
                &templates,
                &links,
                true,
                authority_id,
                revision,
            )
        })
        .await
    }

    /// 原子发布已通过校验的预编译策略集。
    pub(crate) fn publish_prepared_policies(&self, prepared: CompiledPolicies) {
        *self.compiled.write() = prepared;
        crate::auth::engine::closure_cache::invalidate();
    }

    /// 获取快照写入独占门闩，确保落库与策略切换对并发求值呈现同一版本视图。
    pub(crate) async fn write_snapshot_guard(&self) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        self.snapshot_gate.write().await
    }

    /// 在仅同步实体/边（策略未变）时推进本地引擎版本号。
    pub fn advance_revision(&self, revision: u64) {
        self.advance_sync_state(None, revision);
    }

    pub(crate) fn advance_sync_state(&self, authority_id: Option<&str>, revision: u64) {
        let mut guard = self.compiled.write();
        if let Some(auth) = crate::auth::engine::store::normalize_authority_id(authority_id) {
            guard.authority_id = Some(auth.to_owned());
        }
        if revision > guard.revision {
            guard.revision = revision;
        }
        crate::auth::engine::closure_cache::invalidate();
    }

    pub(crate) fn record_authority_id(&self, authority_id: Option<&str>) {
        if let Some(auth) = crate::auth::engine::store::normalize_authority_id(authority_id) {
            let mut guard = self.compiled.write();
            if guard.authority_id.is_none() {
                guard.authority_id = Some(auth.to_owned());
            }
        }
    }

    pub(super) fn needs_store_lookup(
        &self,
        uid: &EntityUid,
        is_effective_resource: bool,
        is_synthetic_collection: bool,
        resource_attrs: &std::collections::BTreeMap<String, AttrValue>,
    ) -> bool {
        if is_effective_resource && is_synthetic_collection {
            return false;
        }
        let Some(projection) = self.entity_projection.as_ref() else {
            return true;
        };
        let Ok(cedar_uid) = crate::auth::engine::store::to_cedar_uid(uid) else {
            return true;
        };
        let Some(spec) = projection.get(cedar_uid.type_name()) else {
            return true;
        };
        if !spec.allowed_parents.is_empty() {
            return true;
        }
        if spec.declared_attrs.is_empty() {
            return false;
        }
        !(is_effective_resource
            && spec
                .declared_attrs
                .iter()
                .all(|key| resource_attrs.contains_key(key)))
    }

    pub(super) fn record_decision(
        &self,
        request: &AuthzRequest,
        effective_resource: &EntityUid,
        decision: &AuthzDecision,
    ) {
        if self.audit_decisions
            && crate::auth::engine::closure_cache::should_record_decision(
                &request.principal,
                &request.action,
                effective_resource,
                decision.is_allowed(),
            )
        {
            let event = AuthzDecisionEvent::from_request_and_decision(request, decision);
            self.audit.record_decision(event);
        }
    }
}
